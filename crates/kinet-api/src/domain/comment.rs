use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::DomainError;

/// Audience visibility of a ticket comment (immutable once created).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum CommentVisibility {
    Public,
    Internal,
}

impl CommentVisibility {
    /// Parse a snake_case comment visibility identifier into `CommentVisibility`.
    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "public" => Ok(Self::Public),
            "internal" => Ok(Self::Internal),
            _ => Err(DomainError::InvalidCommentVisibility(s.to_string())),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
        }
    }
}

impl fmt::Display for CommentVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CommentVisibility {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Prevent flipping comment visibility (`public` <-> `internal`) after creation.
pub fn validate_visibility_unchanged(
    current: CommentVisibility,
    requested: CommentVisibility,
) -> Result<(), DomainError> {
    if current == requested {
        Ok(())
    } else {
        Err(DomainError::ImmutableCommentVisibility {
            current: current.as_str(),
            requested: requested.as_str(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_comment_visibility() {
        assert_eq!(
            CommentVisibility::parse("public").unwrap(),
            CommentVisibility::Public
        );
        assert_eq!(CommentVisibility::Public.as_str(), "public");
        assert_eq!(
            CommentVisibility::parse("internal").unwrap(),
            CommentVisibility::Internal
        );
        assert_eq!(CommentVisibility::Internal.as_str(), "internal");

        assert!(matches!(
            CommentVisibility::parse("private"),
            Err(DomainError::InvalidCommentVisibility(v)) if v == "private"
        ));
    }

    #[test]
    fn rejects_visibility_flip_after_creation() {
        assert!(validate_visibility_unchanged(
            CommentVisibility::Public,
            CommentVisibility::Public
        )
        .is_ok());
        assert!(validate_visibility_unchanged(
            CommentVisibility::Internal,
            CommentVisibility::Internal
        )
        .is_ok());

        assert_eq!(
            validate_visibility_unchanged(CommentVisibility::Internal, CommentVisibility::Public),
            Err(DomainError::ImmutableCommentVisibility {
                current: "internal",
                requested: "public",
            })
        );
        assert_eq!(
            validate_visibility_unchanged(CommentVisibility::Public, CommentVisibility::Internal),
            Err(DomainError::ImmutableCommentVisibility {
                current: "public",
                requested: "internal",
            })
        );
    }
}
