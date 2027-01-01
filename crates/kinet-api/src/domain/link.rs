use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::domain::DomainError;

/// Directed ITSM traceability relationship between two distinct tickets.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum LinkType {
    CausedBy,
    ResolvedBy,
    IncludedIn,
    Duplicates,
    RelatedTo,
}

impl LinkType {
    /// Parse a snake_case ticket link type identifier into `LinkType`.
    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "caused_by" => Ok(Self::CausedBy),
            "resolved_by" => Ok(Self::ResolvedBy),
            "included_in" => Ok(Self::IncludedIn),
            "duplicates" => Ok(Self::Duplicates),
            "related_to" => Ok(Self::RelatedTo),
            _ => Err(DomainError::InvalidLinkType(s.to_string())),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::CausedBy => "caused_by",
            Self::ResolvedBy => "resolved_by",
            Self::IncludedIn => "included_in",
            Self::Duplicates => "duplicates",
            Self::RelatedTo => "related_to",
        }
    }
}

impl fmt::Display for LinkType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LinkType {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Ensure a ticket link does not connect a ticket to itself.
pub fn validate_not_self_link(source: Uuid, target: Uuid) -> Result<(), DomainError> {
    if source == target {
        Err(DomainError::SelfLink(source))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_all_link_types() {
        for (raw, expected) in [
            ("caused_by", LinkType::CausedBy),
            ("resolved_by", LinkType::ResolvedBy),
            ("included_in", LinkType::IncludedIn),
            ("duplicates", LinkType::Duplicates),
            ("related_to", LinkType::RelatedTo),
        ] {
            let parsed = LinkType::parse(raw).unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(parsed.as_str(), raw);
            assert_eq!(raw.parse::<LinkType>().unwrap(), expected);
        }

        assert!(matches!(
            LinkType::parse("blocks"),
            Err(DomainError::InvalidLinkType(v)) if v == "blocks"
        ));
    }

    #[test]
    fn rejects_self_link_and_allows_distinct_tickets() {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();

        assert!(validate_not_self_link(a, b).is_ok());
        assert_eq!(validate_not_self_link(a, a), Err(DomainError::SelfLink(a)));
    }
}
