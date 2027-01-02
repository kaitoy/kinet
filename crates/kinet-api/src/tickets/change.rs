//! What code that changes a ticket works with: who changes it, and the locked ticket row.

use axum::http::HeaderMap;
use serde_json::{Map, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::auth::TenantUser;
use crate::config::Config;
use crate::domain::TicketType;
use crate::error::ApiError;
use crate::notifications::emit::TicketNotificationContext;
use crate::response::request_id;
use crate::schema::TicketSchemaSnapshot;
use crate::AppState;

/// Who changes a ticket, and the settings the change needs.
#[derive(Clone, Copy)]
pub(crate) struct ChangeContext<'a> {
    pub schema: &'a TicketSchemaSnapshot,
    pub config: &'a Config,
    pub tenant_id: Uuid,
    pub actor_id: Uuid,
    pub request_id: Option<&'a str>,
}

impl<'a> ChangeContext<'a> {
    /// Describe a change that `caller` makes in this request.
    pub(crate) fn new(
        state: &'a AppState,
        schema: &'a TicketSchemaSnapshot,
        caller: TenantUser,
        headers: &'a HeaderMap,
    ) -> Self {
        Self {
            schema,
            config: &state.config,
            tenant_id: caller.tenant_id,
            actor_id: caller.user_id,
            request_id: request_id(headers),
        }
    }
}

/// A ticket whose row is locked until the transaction ends, as it was when it got locked.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct LockedTicket {
    pub(crate) id: Uuid,
    pub(crate) tenant_id: Uuid,
    pub(crate) ticket_key: String,
    pub(crate) ticket_type: String,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) status: String,
    pub(crate) details: Value,
    pub(crate) assignee_id: Option<Uuid>,
    pub(crate) assignee_group_id: Option<Uuid>,
    pub(crate) requester_id: Option<Uuid>,
    pub(crate) is_archived: bool,
}

impl LockedTicket {
    /// Load a ticket of the tenant and lock its row.
    pub(crate) async fn lock(
        tx: &mut Transaction<'_, Postgres>,
        tenant_id: Uuid,
        ticket_id: Uuid,
    ) -> Result<Self, ApiError> {
        sqlx::query_as(
            "SELECT id, tenant_id, ticket_key, ticket_type, title, description, status, details,
                    assignee_id, assignee_group_id, requester_id, is_archived
             FROM tickets
             WHERE id = $1 AND tenant_id = $2
             FOR NO KEY UPDATE",
        )
        .bind(ticket_id)
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(ApiError::NotFound)
    }

    pub(crate) fn ticket_type(&self) -> Result<TicketType, ApiError> {
        Ok(TicketType::parse(&self.ticket_type)?)
    }

    pub(crate) fn details(&self) -> Map<String, Value> {
        self.details.as_object().cloned().unwrap_or_default()
    }

    pub(crate) fn notification_context<'a>(
        &'a self,
        ctx: &ChangeContext<'a>,
    ) -> Result<TicketNotificationContext<'a>, ApiError> {
        Ok(TicketNotificationContext {
            ticket_id: self.id,
            tenant_id: self.tenant_id,
            ticket_key: &self.ticket_key,
            ticket_type: self.ticket_type()?,
            title: &self.title,
            description: &self.description,
            actor_id: ctx.actor_id,
            current_assignee_id: self.assignee_id,
            current_assignee_group_id: self.assignee_group_id,
            current_requester_id: self.requester_id,
            app_base_url: ctx.config.app_base_url.as_deref(),
            email_config: &ctx.config.email_worker,
            max_recipients_per_event: ctx.config.notification_max_recipients_per_event,
        })
    }
}
