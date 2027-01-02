use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if openapi
            .info
            .license
            .as_ref()
            .is_some_and(|license| license.name.trim().is_empty())
        {
            openapi.info.license = None;
        }
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer_auth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .description(Some(
                        "Short-lived RS256 access token issued by POST /api/v1/auth/login or POST /api/v1/auth/refresh, or an API key (`kinet_…`) on the endpoints its scopes allow",
                    ))
                    .build(),
            ),
        );
    }
}

/// Central OpenAPI 3.1 specification for `kinet-api`.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "kinet API",
        version = "0.1.0",
        description = "Local-first ITSM platform backend API for operators and requesters."
    ),
    modifiers(&SecurityAddon),
    tags(
        (name = "health", description = "Liveness and readiness probes"),
        (name = "auth", description = "Authentication, session refresh, and JWKS"),
        (name = "oauth", description = "OAuth 2.1 authorization of MCP clients and the apps users have connected"),
        (name = "sync", description = "Authoritative PowerSync operator mutation upload"),
        (name = "tickets", description = "Operator on-demand ticket search, detail, audit logs, and reopen"),
        (name = "portal", description = "Requester self-service portal endpoints"),
        (name = "attachments", description = "Operator ticket and comment file attachments"),
        (name = "schema", description = "Ticket field and selectable option schema management"),
        (name = "users", description = "Admin user account and user group management"),
        (name = "tenant", description = "Tenant-wide administration settings"),
        (name = "platform", description = "Super admin tenant management and impersonation history"),
        (name = "approvals", description = "Approval policies, approval steps of tickets, and decisions"),
        (name = "automation", description = "Automation rules that change tickets by themselves, and what they did"),
        (name = "alerts", description = "Alert ingestion from monitoring tools and its integrations"),
        (name = "api-keys", description = "Admin management of API keys for scripts and monitoring tools"),
        (name = "queues", description = "Admin custom ticket queue management"),
        (name = "notifications", description = "In-app user notifications, email preferences, and admin SMTP/outbox management")
    ),
    paths(
        crate::healthz,
        crate::automation::routes::list_rules,
        crate::automation::routes::create_rule,
        crate::automation::routes::update_rule,
        crate::automation::routes::delete_rule,
        crate::automation::routes::reorder_rules,
        crate::automation::routes::dry_run_rule,
        crate::automation::routes::count_idle,
        crate::automation::routes::list_executions,
        crate::alerts::ingest_alerts,
        crate::alerts::get_ticket_external_ref,
        crate::alerts::routes::list_alert_integrations,
        crate::alerts::routes::create_alert_integration,
        crate::alerts::routes::update_alert_integration,
        crate::alerts::routes::list_alert_logs,
        crate::api_keys::list_api_keys,
        crate::api_keys::create_api_key,
        crate::api_keys::rotate_api_key,
        crate::api_keys::revoke_api_key,
        crate::api_keys::list_api_key_audit_logs,
        crate::readyz,
        crate::auth::routes::jwks,
        crate::auth::routes::login,
        crate::auth::routes::login_totp,
        crate::auth::routes::login_options,
        crate::signup::request_signup,
        crate::signup::complete_signup,
        crate::auth::session::refresh,
        crate::auth::session::select_tenant,
        crate::auth::session::impersonate,
        crate::auth::session::stop_impersonating,
        crate::tenants::list_tenants,
        crate::tenants::get_tenant,
        crate::tenants::create_tenant,
        crate::tenants::update_tenant,
        crate::tenants::list_tenant_users,
        crate::tenants::list_impersonations,
        crate::tenants::get_tenant_settings,
        crate::tenants::update_tenant_settings,
        crate::captcha::routes::platform_get_captcha_settings,
        crate::captcha::routes::platform_update_captcha_settings,
        crate::auth::routes::logout,
        crate::auth::routes::me,
        crate::auth::routes::update_me,
        crate::auth::routes::update_my_totp,
        crate::auth::routes::change_my_password,
        crate::auth::email_verification::verify_email,
        crate::auth::email_verification::resend_verification,
        crate::oauth::protected_resource_metadata,
        crate::oauth::authorization_server_metadata,
        crate::oauth::issue_token,
        crate::oauth::preview_authorization,
        crate::oauth::decide_authorization,
        crate::oauth::list_connections,
        crate::oauth::delete_connection,
        crate::users::avatar::upload_my_avatar,
        crate::users::avatar::delete_my_avatar,
        crate::users::avatar::get_user_avatar,
        crate::sync::upload::handle_upload,
        crate::tickets::write::create_ticket,
        crate::tickets::write::update_ticket,
        crate::tickets::write::create_ticket_comment,
        crate::tickets::search::search_tickets,
        crate::tickets::search::resolve_ticket_names,
        crate::tickets::search::get_ticket_detail,
        crate::tickets::search::list_ticket_comments,
        crate::tickets::search::list_ticket_links,
        crate::tickets::search::list_ticket_watchers,
        crate::tickets::search::get_ticket_audit_logs,
        crate::tickets::reopen::handle_reopen,
        crate::tickets::suggestions::suggest_ticket_fields,
        crate::portal::routes::list_tickets,
        crate::portal::routes::create_ticket,
        crate::portal::routes::get_ticket_detail,
        crate::portal::routes::list_comments,
        crate::portal::routes::add_comment,
        crate::portal::routes::cancel_ticket,
        crate::portal::routes::list_participants,
        crate::portal::routes::add_participant,
        crate::portal::routes::remove_participant,
        crate::attachments::list_attachments,
        crate::attachments::upload_ticket_attachment,
        crate::attachments::download_attachment,
        crate::attachments::attachment_download_link,
        crate::attachments::download_attachment_with_token,
        crate::attachments::delete_attachment,
        crate::attachments::portal_list_attachments,
        crate::attachments::portal_upload_attachment,
        crate::attachments::portal_download_attachment,
        crate::attachments::portal_attachment_download_link,
        crate::attachments::multipart::create_upload_session,
        crate::attachments::multipart::get_upload_session,
        crate::attachments::multipart::upload_part,
        crate::attachments::multipart::upload_with_token,
        crate::attachments::multipart::complete_upload_session,
        crate::attachments::multipart::abort_upload_session,
        crate::attachments::multipart::portal_create_upload_session,
        crate::attachments::multipart::portal_get_upload_session,
        crate::attachments::multipart::portal_upload_part,
        crate::attachments::multipart::portal_complete_upload_session,
        crate::attachments::multipart::portal_abort_upload_session,
        crate::schema::routes::get_schema,
        crate::schema::routes::get_portal_schema,
        crate::schema::routes::create_field,
        crate::schema::routes::update_field,
        crate::schema::routes::reorder_fields,
        crate::schema::routes::delete_field,
        crate::schema::routes::create_option,
        crate::schema::routes::update_option,
        crate::schema::routes::reorder_options,
        crate::schema::routes::delete_option,
        crate::schema::routes::list_schema_audit_logs,
        crate::users::routes::list_users,
        crate::users::routes::resolve_user_names,
        crate::users::routes::create_user,
        crate::users::routes::update_user,
        crate::users::routes::reset_user_password,
        crate::users::routes::reset_user_totp,
        crate::groups::list_groups,
        crate::groups::create_group,
        crate::groups::update_group,
        crate::groups::add_member,
        crate::groups::remove_member,
        crate::approvals::policies::list_policies,
        crate::approvals::policies::create_policy,
        crate::approvals::policies::update_policy,
        crate::approvals::policies::delete_policy,
        crate::approvals::routes::list_ticket_approvals,
        crate::approvals::routes::create_approval,
        crate::approvals::routes::override_approvals,
        crate::approvals::routes::decide_approval,
        crate::approvals::routes::cancel_approval,
        crate::approvals::routes::replace_approvers,
        crate::approvals::routes::list_my_approvals,
        crate::approvals::routes::portal_decide_approval,
        crate::queues::list_queues,
        crate::queues::create_queue,
        crate::queues::update_queue,
        crate::queues::delete_queue,
        crate::notifications::routes::list_notifications,
        crate::notifications::routes::mark_all_read,
        crate::notifications::routes::update_notification,
        crate::notifications::routes::delete_notification,
        crate::notifications::preferences::get_preferences,
        crate::notifications::preferences::update_preferences,
        crate::notifications::admin_routes::admin_get_smtp_settings,
        crate::notifications::admin_routes::admin_update_smtp_settings,
        crate::notifications::admin_routes::admin_send_smtp_test_email,
        crate::notifications::admin_routes::admin_list_notification_outbox,
        crate::notifications::admin_routes::admin_get_notification_outbox_item,
        crate::notifications::admin_routes::admin_retry_notification_outbox_item,
        crate::notifications::admin_routes::admin_delete_notification_outbox_item,
    ),
    components(
        schemas(
            crate::HealthStatusResponse,
            crate::response::ApiMeta,
            crate::response::ApiEnvelopeError,
            crate::query::ResolveIdsRequest,
            crate::error::ErrorResponse,
            crate::error::FieldConflict,
            crate::auth::Role,
            crate::auth::AvatarStyle,
            crate::auth::routes::JwkKey,
            crate::auth::routes::JwksResponse,
            crate::auth::routes::LoginRequest,
            crate::auth::routes::LoginOptionsResponse,
            crate::captcha::CaptchaProvider,
            crate::captcha::RecaptchaMode,
            crate::captcha::PublicCaptchaConfig,
            crate::captcha::CaptchaSettingsResponse,
            crate::captcha::UpdateCaptchaSettingsRequest,
            crate::signup::SignupRequest,
            crate::signup::CompleteSignupRequest,
            crate::auth::routes::AuthUserSummary,
            crate::auth::routes::AuthTokenResponse,
            crate::auth::totp::TotpChallengeMode,
            crate::auth::routes::TotpChallengeResponse,
            crate::auth::routes::LoginResponse,
            crate::auth::routes::VerifyLoginTotpRequest,
            crate::auth::routes::UserProfileResponse,
            crate::auth::routes::UpdateMyProfileRequest,
            crate::auth::routes::UpdateMyTotpRequest,
            crate::auth::routes::ChangeMyPasswordRequest,
            crate::auth::email_verification::VerifyEmailRequest,
            crate::auth::email_verification::VerifyEmailResponse,
            crate::oauth::ProtectedResourceMetadata,
            crate::oauth::AuthorizationServerMetadata,
            crate::oauth::AuthorizationRequest,
            crate::oauth::AuthorizationPreview,
            crate::oauth::AuthorizationDecisionRequest,
            crate::oauth::AuthorizationDecisionResponse,
            crate::oauth::TokenRequest,
            crate::oauth::TokenResponse,
            crate::oauth::OauthConnection,
            crate::users::avatar::AvatarUploadForm,
            crate::domain::TicketType,
            crate::domain::Priority,
            crate::domain::CommentVisibility,
            crate::domain::LinkType,
            crate::sync::upload::SyncUploadRequest,
            crate::sync::upload::CrudOp,
            crate::sync::upload::SyncUploadResponse,
            crate::tickets::TicketRecord,
            crate::tickets::write::WrittenTicket,
            crate::tickets::write::TicketReceipt,
            crate::tickets::write::CreateTicketRequest,
            crate::tickets::write::UpdateTicketRequest,
            crate::tickets::write::CreateTicketCommentRequest,
            crate::automation::AutomationTrigger,
            crate::automation::ConditionOp,
            crate::automation::AutomationCondition,
            crate::automation::AutomationAction,
            crate::automation::AutomationStatus,
            crate::automation::LinkedComment,
            crate::automation::AppliedAction,
            crate::automation::StatusChange,
            crate::automation::routes::AutomationRuleResponse,
            crate::automation::routes::AutomationRuleRequest,
            crate::automation::routes::ReorderAutomationRulesRequest,
            crate::automation::routes::DryRunAutomationRuleRequest,
            crate::automation::routes::DryRunAutomationRuleResponse,
            crate::automation::routes::CountIdleTicketsRequest,
            crate::automation::routes::CountIdleTicketsResponse,
            crate::automation::routes::AutomationExecutionItem,
            crate::alerts::AlertSource,
            crate::alerts::ResolveAction,
            crate::alerts::SeverityMapping,
            crate::alerts::AlertOutcome,
            crate::alerts::AlertResult,
            crate::alerts::IngestAlertsResponse,
            crate::alerts::TicketExternalRef,
            crate::alerts::routes::AlertIntegrationResponse,
            crate::alerts::routes::AlertIntegrationSecretResponse,
            crate::alerts::routes::CreateAlertIntegrationRequest,
            crate::alerts::routes::UpdateAlertIntegrationRequest,
            crate::alerts::routes::AlertLogItem,
            crate::api_keys::ApiKeyScope,
            crate::api_keys::ApiKeyResponse,
            crate::api_keys::ApiKeySecretResponse,
            crate::api_keys::CreateApiKeyRequest,
            crate::api_keys::RotateApiKeyRequest,
            crate::api_keys::ApiKeyAuditLogItem,
            crate::tickets::search::TicketCommentItem,
            crate::tickets::search::TicketLinkItem,
            crate::tickets::search::TicketDetailResponse,
            crate::tickets::search::TicketWatcherItem,
            crate::tickets::search::AuditLogItem,
            crate::tickets::search::ResolvedTicketName,
            crate::tickets::suggestions::TicketSuggestionsRequest,
            crate::tickets::suggestions::FieldSuggestion,
            crate::tickets::suggestions::DetailFieldSuggestion,
            crate::tickets::suggestions::LinkedTicketSuggestion,
            crate::tickets::suggestions::TicketSuggestionsResponse,
            crate::portal::routes::CreatePortalTicketRequest,
            crate::portal::routes::CreatePortalCommentRequest,
            crate::portal::routes::PortalTicketRecord,
            crate::portal::routes::PortalTicketDetailResponse,
            crate::attachments::TicketAttachmentRecord,
            crate::attachments::AttachmentSettings,
            crate::attachments::AttachmentUploadForm,
            crate::attachments::AttachmentDownloadLink,
            crate::attachments::multipart::CreateUploadRequest,
            crate::attachments::multipart::PortalCreateUploadRequest,
            crate::attachments::multipart::UploadSessionResponse,
            crate::portal::routes::PortalCommentResponse,
        crate::portal::routes::AddPortalParticipantRequest,
        crate::portal::routes::PortalParticipant,
            crate::schema::FieldScope,
            crate::schema::FieldKind,
            crate::schema::StorageKind,
            crate::schema::FieldOptionRecord,
            crate::schema::FieldDefinitionRecord,
            crate::schema::FieldWithOptions,
            crate::schema::routes::TicketSchemaResponse,
            crate::schema::routes::CreateInitialOptionInput,
            crate::schema::routes::CreateFieldRequest,
            crate::schema::routes::UpdateFieldRequest,
            crate::schema::routes::ReorderFieldsRequest,
            crate::schema::routes::CreateOptionRequest,
            crate::schema::routes::UpdateOptionRequest,
            crate::schema::routes::ReorderOptionsRequest,
            crate::schema::routes::SchemaAuditLogItem,
            crate::users::routes::ManagedUserResponse,
            crate::users::routes::ResolvedUserName,
            crate::users::routes::CreateManagedUserRequest,
            crate::users::routes::UpdateUserRequest,
            crate::users::routes::ResetUserPasswordRequest,
            crate::tenants::TenantSettingsResponse,
            crate::tenants::UpdateTenantSettingsRequest,
            crate::groups::UserGroupResponse,
            crate::groups::CreateUserGroupRequest,
            crate::groups::UpdateUserGroupRequest,
            crate::approvals::policies::QuorumMode,
            crate::approvals::policies::ApprovalPolicyResponse,
            crate::approvals::policies::ApprovalPolicyRequest,
            crate::approvals::routes::ApprovalDecisionItem,
            crate::approvals::routes::TicketApprovalResponse,
            crate::approvals::routes::CreateApprovalRequest,
            crate::approvals::routes::ReplaceApproversRequest,
            crate::approvals::routes::ApprovalVote,
            crate::approvals::routes::DecideApprovalRequest,
            crate::approvals::routes::OverrideApprovalsRequest,
            crate::approvals::routes::PortalApprovalField,
            crate::approvals::routes::PortalApprovalItem,
            crate::queues::TicketQueueResponse,
            crate::queues::CreateTicketQueueRequest,
            crate::queues::UpdateTicketQueueRequest,
            crate::notifications::NotificationType,
            crate::notifications::NotificationRecord,
            crate::notifications::NotificationListResponse,
            crate::notifications::UpdateNotificationRequest,
            crate::notifications::MarkAllReadResponse,
            crate::notifications::preferences::NotificationPreferenceItem,
            crate::notifications::preferences::NotificationPreferencesResponse,
            crate::notifications::preferences::UpdateNotificationPreferencesRequest,
            crate::notifications::smtp::SmtpSecurity,
            crate::notifications::smtp::SmtpSettingsResponse,
            crate::notifications::smtp::UpdateSmtpSettingsRequest,
            crate::notifications::admin_routes::SendTestEmailResponse,
            crate::notifications::admin_routes::NotificationOutboxStatus,
            crate::notifications::admin_routes::NotificationOutboxRecord,
            crate::notifications::admin_routes::NotificationOutboxListResponse,
        )
    )
)]
pub struct ApiDoc;

/// Render the OpenAPI 3.1 document as deterministic, pretty-printed JSON with a trailing newline.
pub fn openapi_json_pretty() -> Result<String, serde_json::Error> {
    let mut rendered = serde_json::to_string_pretty(&ApiDoc::openapi())?;
    rendered.push('\n');
    Ok(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_openapi_3_1_with_all_expected_paths_and_security() {
        let doc = ApiDoc::openapi();
        let json: serde_json::Value = serde_json::to_value(&doc).expect("serialize OpenAPI");

        assert_eq!(json["openapi"], "3.1.0");
        assert_eq!(json["info"]["title"], "kinet API");
        assert_eq!(
            json["components"]["securitySchemes"]["bearer_auth"]["type"],
            "http"
        );
        assert_eq!(
            json["components"]["securitySchemes"]["bearer_auth"]["scheme"],
            "bearer"
        );

        let paths = json["paths"].as_object().expect("paths object");
        let expected_paths = [
            "/healthz",
            "/readyz",
            "/api/v1/integrations/alerts",
            "/api/v1/automation-rules",
            "/api/v1/automation-rules/reorder",
            "/api/v1/automation-rules/dry-run",
            "/api/v1/automation-rules/count-idle",
            "/api/v1/automation-rules/executions",
            "/api/v1/automation-rules/{id}",
            "/api/v1/alert-integrations",
            "/api/v1/alert-integrations/logs",
            "/api/v1/alert-integrations/{id}",
            "/api/v1/tickets/{id}/external-ref",
            "/api/v1/api-keys",
            "/api/v1/api-keys/audit-logs",
            "/api/v1/api-keys/{id}/rotate",
            "/api/v1/api-keys/{id}/revoke",
            "/api/v1/tickets",
            "/.well-known/jwks.json",
            "/.well-known/oauth-protected-resource/mcp",
            "/.well-known/oauth-authorization-server",
            "/oauth/token",
            "/api/v1/oauth/authorization",
            "/api/v1/oauth/connections",
            "/api/v1/oauth/connections/{id}",
            "/api/v1/auth/login",
            "/api/v1/auth/login/totp",
            "/api/v1/auth/refresh",
            "/api/v1/auth/logout",
            "/api/v1/auth/me",
            "/api/v1/auth/me/totp",
            "/api/v1/auth/me/avatar",
            "/api/v1/auth/me/resend-verification",
            "/api/v1/auth/verify-email",
            "/api/v1/sync/upload",
            "/api/v1/tickets/search",
            "/api/v1/tickets/resolve-names",
            "/api/v1/tickets/{id}",
            "/api/v1/tickets/{id}/comments",
            "/api/v1/tickets/{id}/links",
            "/api/v1/tickets/{id}/watchers",
            "/api/v1/tickets/{id}/audit-logs",
            "/api/v1/tickets/{id}/reopen",
            "/api/v1/tickets/{id}/suggestions",
            "/api/v1/portal/tickets",
            "/api/v1/portal/tickets/{id}",
            "/api/v1/portal/tickets/{id}/comments",
            "/api/v1/portal/tickets/{id}/cancel",
            "/api/v1/portal/tickets/{id}/participants",
            "/api/v1/portal/tickets/{id}/participants/{participant_id}",
            "/api/v1/portal/tickets/{id}/attachments",
            "/api/v1/portal/tickets/{id}/attachments/uploads",
            "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download",
            "/api/v1/portal/tickets/{id}/attachments/{attachment_id}/download-link",
            "/api/v1/portal/attachments/uploads/{upload_id}",
            "/api/v1/portal/attachments/uploads/{upload_id}/parts/{part_number}",
            "/api/v1/portal/attachments/uploads/{upload_id}/complete",
            "/api/v1/tickets/{id}/attachments",
            "/api/v1/tickets/{id}/attachments/uploads",
            "/api/v1/attachments/{id}",
            "/api/v1/attachments/{id}/download",
            "/api/v1/attachments/{id}/download-link",
            "/api/v1/attachments/download",
            "/api/v1/attachments/upload",
            "/api/v1/attachments/uploads/{upload_id}",
            "/api/v1/attachments/uploads/{upload_id}/parts/{part_number}",
            "/api/v1/attachments/uploads/{upload_id}/complete",
            "/api/v1/portal/schema",
            "/api/v1/schema",
            "/api/v1/schema/fields",
            "/api/v1/schema/fields/{id}",
            "/api/v1/schema/fields/reorder",
            "/api/v1/schema/fields/{id}/options",
            "/api/v1/schema/fields/{id}/options/reorder",
            "/api/v1/schema/options/{id}",
            "/api/v1/schema/audit-logs",
            "/api/v1/users",
            "/api/v1/users/resolve-names",
            "/api/v1/users/{id}",
            "/api/v1/users/{id}/avatar",
            "/api/v1/users/{id}/reset-password",
            "/api/v1/users/{id}/reset-totp",
            "/api/v1/user-groups",
            "/api/v1/user-groups/{id}",
            "/api/v1/user-groups/{id}/members/{user_id}",
            "/api/v1/ticket-queues",
            "/api/v1/ticket-queues/{id}",
            "/api/v1/notifications",
            "/api/v1/notifications/read-all",
            "/api/v1/notifications/preferences",
            "/api/v1/notifications/{id}",
            "/api/v1/admin/notifications/smtp",
            "/api/v1/admin/notifications/smtp/test",
            "/api/v1/admin/notifications/outbox",
            "/api/v1/admin/notifications/outbox/{id}",
            "/api/v1/admin/notifications/outbox/{id}/retry",
            "/api/v1/auth/login-options",
            "/api/v1/auth/me/password",
            "/api/v1/auth/signup",
            "/api/v1/auth/signup/complete",
            "/api/v1/auth/tenant",
            "/api/v1/auth/impersonate",
            "/api/v1/auth/impersonate/stop",
            "/api/v1/platform/tenants",
            "/api/v1/platform/tenants/{id}",
            "/api/v1/platform/tenants/{id}/users",
            "/api/v1/platform/impersonations",
            "/api/v1/platform/captcha",
            "/api/v1/tenant/settings",
            "/api/v1/approval-policies",
            "/api/v1/approval-policies/{id}",
            "/api/v1/tickets/{id}/approvals",
            "/api/v1/tickets/{id}/approvals/override",
            "/api/v1/approvals/{id}/decide",
            "/api/v1/approvals/{id}/cancel",
            "/api/v1/approvals/{id}/approvers",
            "/api/v1/portal/approvals",
            "/api/v1/portal/approvals/{id}/decide",
        ];

        for expected in expected_paths {
            assert!(
                paths.contains_key(expected),
                "OpenAPI spec is missing expected path '{expected}'"
            );
        }
        assert_eq!(paths.len(), expected_paths.len());

        let role_enum = json["components"]["schemas"]["Role"]["enum"]
            .as_array()
            .expect("Role schema enum array");
        assert!(
            role_enum.contains(&serde_json::json!("admin")),
            "Role schema enum should include 'admin'"
        );
        assert!(
            role_enum.contains(&serde_json::json!("operator")),
            "Role schema enum should include 'operator'"
        );
        assert!(
            role_enum.contains(&serde_json::json!("requester")),
            "Role schema enum should include 'requester'"
        );

        // Serialization must be deterministic across repeated calls.
        let first = openapi_json_pretty().expect("first render");
        let second = openapi_json_pretty().expect("second render");
        assert_eq!(first, second);
    }

    /// Lists that need no paging, with the reason.
    const UNPAGED_LISTS: &[(&str, &str)] = &[(
        "/api/v1/notifications/preferences",
        "one entry per notification type",
    )];

    /// Follow `$ref`s and merge the properties of an `allOf`.
    fn resolve(doc: &serde_json::Value, schema: &serde_json::Value) -> serde_json::Value {
        if let Some(target) = schema["$ref"].as_str() {
            let target = doc.pointer(target.trim_start_matches('#'));
            return resolve(doc, target.expect("$ref target"));
        }
        let Some(parts) = schema["allOf"].as_array() else {
            return schema.clone();
        };
        let mut properties = serde_json::Map::new();
        for part in parts {
            if let Some(more) = resolve(doc, part)["properties"].as_object() {
                properties.extend(more.clone());
            }
        }
        serde_json::json!({ "properties": properties })
    }

    #[test]
    fn list_endpoints_share_paging_filter_and_sort_parameters() {
        let doc = serde_json::to_value(ApiDoc::openapi()).expect("serialize OpenAPI");
        let mut lists = Vec::new();
        let mut problems = Vec::new();
        for (path, item) in doc["paths"].as_object().expect("paths object") {
            let get = &item["get"];
            let body = &get["responses"]["200"]["content"]["application/json"]["schema"];
            let data = resolve(&doc, &resolve(&doc, body)["properties"]["data"]);
            let is_array = |schema: &serde_json::Value| schema["type"] == "array";
            if !is_array(&data) && !is_array(&resolve(&doc, &data["properties"]["items"])) {
                continue;
            }
            lists.push(path.as_str());
            if UNPAGED_LISTS.iter().any(|(unpaged, _)| unpaged == path) {
                continue;
            }
            let has_parameter = |name: &str| {
                get["parameters"].as_array().is_some_and(|parameters| {
                    parameters
                        .iter()
                        .any(|parameter| parameter["in"] == "query" && parameter["name"] == name)
                })
            };
            for name in ["limit", "offset", "s", "q"] {
                if !has_parameter(name) {
                    problems.push(format!("GET {path} lacks the query parameter '{name}'"));
                }
            }
            for name in ["items", "total", "limit", "offset"] {
                if data["properties"][name].is_null() {
                    problems.push(format!("GET {path} lacks '{name}' in its response"));
                }
            }
        }
        assert!(
            problems.is_empty(),
            "list endpoints must use `query::fetch_page` (see AGENTS.md):\n{}",
            problems.join("\n")
        );
        // Guards the detection above; a new list raises the count.
        assert!(lists.len() >= 20, "found only {lists:?}");
    }
}
