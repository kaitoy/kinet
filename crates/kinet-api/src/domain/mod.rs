pub mod comment;
pub mod conflict;
pub mod link;
pub mod ticket;

use uuid::Uuid;

use crate::error::ApiError;

pub use comment::CommentVisibility;
pub use conflict::{
    resolve_ticket_patch, MergeOutcome, MergedTicketFields, TicketPatch, TicketSnapshot,
};
pub use link::LinkType;
pub use ticket::{
    validate_comment_body, validate_details_json_size, validate_ticket_description,
    validate_ticket_title, Priority, TicketType, MAX_COMMENT_BODY_CHARS, MAX_DETAILS_JSON_BYTES,
    MAX_DETAIL_TEXTAREA_CHARS, MAX_DETAIL_TEXT_CHARS, MAX_TICKET_DESCRIPTION_CHARS,
    MAX_TICKET_TITLE_CHARS,
};

/// Domain validation and business-rule errors independent of HTTP/DB transport.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    #[error("invalid ticket type: {0}")]
    InvalidTicketType(String),
    #[error("invalid status '{status}' for ticket type '{ticket_type}'")]
    InvalidStatus {
        ticket_type: &'static str,
        status: String,
    },
    #[error("invalid priority: {0}")]
    InvalidPriority(String),
    #[error("invalid details for ticket type '{ticket_type}': {reason}")]
    InvalidDetails {
        ticket_type: &'static str,
        reason: String,
    },
    #[error("invalid link type: {0}")]
    InvalidLinkType(String),
    #[error("cannot link a ticket to itself ({0})")]
    SelfLink(Uuid),
    #[error("invalid comment visibility: {0}")]
    InvalidCommentVisibility(String),
    #[error(
        "comment visibility cannot be changed after creation (current: '{current}', requested: '{requested}')"
    )]
    ImmutableCommentVisibility {
        current: &'static str,
        requested: &'static str,
    },
}

impl From<DomainError> for ApiError {
    fn from(err: DomainError) -> Self {
        Self::Validation(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_error_maps_to_api_validation_error_and_implements_std_error() {
        let err = DomainError::InvalidTicketType("epic".to_string());
        let _: &dyn std::error::Error = &err;
        let display = err.to_string();
        assert!(display.contains("epic"));

        let api_err: ApiError = err.into();
        match api_err {
            ApiError::Validation(msg) => assert_eq!(msg, display),
            other => panic!("expected ApiError::Validation, got {other:?}"),
        }
    }
}
