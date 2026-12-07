//! Domain-agnostic Jev-compatible Decision API wire types, client, and answer resolution helpers.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::ApiError;

/// Async HTTP client implementation for Jev-compatible Decision APIs.
pub mod client;

pub use client::DecisionClient;

/// Question primitive sent to a Jev-compatible Decision API endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecisionQuestion {
    /// Multi-class discrete choice classification over named criteria options.
    Choice {
        /// Prompt instructions guiding the decision model.
        instructions: String,
        /// Allowed option keys mapped to their selection criteria descriptions.
        criteria: BTreeMap<String, String>,
    },
    /// Rubric-based scoring question across ordered criteria descriptions.
    Score {
        /// Prompt instructions guiding the scoring model.
        instructions: String,
        /// Ordered rubric criteria statements.
        criteria: Vec<String>,
    },
    /// Binary relevance/probability ("noul") evaluation question.
    Noul {
        /// Prompt instructions guiding the binary evaluation.
        instructions: String,
    },
}

/// Confidence score returned either as a numeric probability or a qualitative label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ConfidenceValue {
    /// Numeric confidence score (expected in `[0.0, 1.0]`).
    Numeric(f64),
    /// Qualitative confidence label such as `"high"`, `"medium"`, or `"low"`.
    Label(String),
}

/// Tolerant wire representation of a single answer entry returned by Jev, Microsoft Decision 1.1, or Gemini Decision 1.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DecisionAnswer {
    /// Optional answer type discriminator echoed by some providers.
    #[serde(rename = "type", alias = "answer_type", default)]
    pub answer_type: Option<String>,
    /// Explicit winning choice key for `choice` questions.
    #[serde(default)]
    pub choice: Option<String>,
    /// Per-option probability distribution for `choice` questions.
    #[serde(default)]
    pub probabilities: Option<BTreeMap<String, f64>>,
    /// Jev binary probability field for `noul` questions.
    #[serde(default)]
    pub noul: Option<f64>,
    /// Microsoft / Gemini binary probability field for `noul` questions.
    #[serde(default)]
    pub probability: Option<f64>,
    /// Rubric score returned for `score` questions.
    #[serde(default)]
    pub score: Option<f64>,
    /// Rubric legend text returned for `score` questions.
    #[serde(default)]
    pub legend: Option<String>,
    /// Optional confidence value expressed numerically or as a qualitative label.
    #[serde(default)]
    pub confidence: Option<ConfidenceValue>,
}

/// Top-level JSON response envelope returned by Jev-compatible Decision APIs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DecisionResponse {
    /// Map of question identifier to parsed answer payload.
    #[serde(default)]
    pub answers: BTreeMap<String, DecisionAnswer>,
}

/// Resolved winning choice option and clamped `[0.0, 1.0]` confidence score.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceResolution {
    /// Selected option key guaranteed to be present in the caller's allowed option list.
    pub value: String,
    /// Clamped confidence score in `[0.0, 1.0]`.
    pub confidence: f64,
}

/// Errors produced while configuring or invoking the Decision API client.
#[derive(Debug, thiserror::Error)]
pub enum DecisionClientError {
    /// Upstream HTTP request exceeded the configured timeout.
    #[error("decision API request timed out")]
    Timeout,
    /// Upstream HTTP endpoint returned a non-2xx status code.
    #[error("decision API returned status {0}")]
    UpstreamStatus(u16),
    /// Network or HTTP transport error occurred while contacting upstream.
    #[error("decision API transport error: {0}")]
    Transport(String),
    /// Upstream returned a payload that could not be parsed as a Decision API response.
    #[error("decision API returned invalid response: {0}")]
    InvalidResponse(String),
    /// Client configuration or request serialization failed locally.
    #[error("invalid decision API configuration: {0}")]
    InvalidConfig(String),
}

impl From<DecisionClientError> for ApiError {
    fn from(err: DecisionClientError) -> Self {
        match err {
            DecisionClientError::Timeout => {
                ApiError::GatewayTimeout("Decision API request timed out".to_string())
            }
            DecisionClientError::UpstreamStatus(_)
            | DecisionClientError::Transport(_)
            | DecisionClientError::InvalidResponse(_)
            | DecisionClientError::InvalidConfig(_) => {
                ApiError::BadGateway("Decision API request failed".to_string())
            }
        }
    }
}

/// Resolve a `choice` question answer against `allowed` option keys with tolerant probability and confidence handling.
pub fn resolve_choice_answer(
    answer: &DecisionAnswer,
    allowed: &[&str],
) -> Option<ChoiceResolution> {
    if allowed.is_empty() {
        return None;
    }

    if let Some(choice) = answer.choice.as_deref() {
        if allowed.contains(&choice) {
            let confidence = answer
                .probabilities
                .as_ref()
                .and_then(|probs| probs.get(choice).copied())
                .and_then(sanitize_confidence)
                .unwrap_or_else(|| fallback_confidence(answer));

            return Some(ChoiceResolution {
                value: choice.to_string(),
                confidence,
            });
        }
    }

    let probs = answer.probabilities.as_ref()?;
    let mut best: Option<(&str, f64)> = None;
    for (key, &raw_prob) in probs {
        if !allowed.contains(&key.as_str()) || !raw_prob.is_finite() {
            continue;
        }
        // Strict `>` preserves deterministic tie-breaking by ascending BTreeMap key order.
        if best.is_none_or(|(_, best_prob)| raw_prob > best_prob) {
            best = Some((key.as_str(), raw_prob));
        }
    }

    best.map(|(key, prob)| ChoiceResolution {
        value: key.to_string(),
        confidence: prob.clamp(0.0, 1.0),
    })
}

fn sanitize_confidence(value: f64) -> Option<f64> {
    if value.is_finite() {
        Some(value.clamp(0.0, 1.0))
    } else {
        None
    }
}

fn fallback_confidence(answer: &DecisionAnswer) -> f64 {
    match answer.confidence.as_ref() {
        Some(ConfidenceValue::Numeric(v)) => sanitize_confidence(*v).unwrap_or(0.0),
        Some(ConfidenceValue::Label(label)) => match label.trim().to_ascii_lowercase().as_str() {
            "high" => 0.85,
            "medium" => 0.65,
            "low" => 0.40,
            _ => 0.0,
        },
        None => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_choice_uses_choice_and_probability() {
        let mut probs = BTreeMap::new();
        probs.insert("high".to_string(), 0.91);
        probs.insert("low".to_string(), 0.09);

        let answer = DecisionAnswer {
            answer_type: Some("choice".to_string()),
            choice: Some("high".to_string()),
            probabilities: Some(probs),
            ..Default::default()
        };

        let resolved = resolve_choice_answer(&answer, &["urgent", "high", "medium", "low"])
            .expect("should resolve allowed choice");
        assert_eq!(resolved.value, "high");
        assert!((resolved.confidence - 0.91).abs() < 1e-9);
    }

    #[test]
    fn resolve_choice_infers_top_option_when_choice_field_omitted() {
        let mut probs = BTreeMap::new();
        probs.insert("sev2".to_string(), 0.82);
        probs.insert("sev3".to_string(), 0.18);

        let answer = DecisionAnswer {
            choice: None,
            probabilities: Some(probs),
            ..Default::default()
        };

        let resolved = resolve_choice_answer(&answer, &["sev1", "sev2", "sev3", "sev4"])
            .expect("should infer top option from probabilities");
        assert_eq!(resolved.value, "sev2");
        assert!((resolved.confidence - 0.82).abs() < 1e-9);
    }

    #[test]
    fn resolve_choice_ignores_disallowed_options_and_clamps_invalid_scores() {
        // Unknown key "critical": 0.99 ignored in favor of allowed "urgent": 0.72
        let mut probs = BTreeMap::new();
        probs.insert("critical".to_string(), 0.99);
        probs.insert("urgent".to_string(), 0.72);
        probs.insert("high".to_string(), f64::NAN);
        probs.insert("medium".to_string(), f64::INFINITY);

        let answer = DecisionAnswer {
            choice: Some("critical".to_string()),
            probabilities: Some(probs),
            ..Default::default()
        };
        let resolved = resolve_choice_answer(&answer, &["urgent", "high", "medium", "low"])
            .expect("should ignore disallowed choice and non-finite scores");
        assert_eq!(resolved.value, "urgent");
        assert!((resolved.confidence - 0.72).abs() < 1e-9);

        // Probability 1.5 clamped to 1.0; negative probability clamped to 0.0
        let mut over_probs = BTreeMap::new();
        over_probs.insert("high".to_string(), 1.5);
        let over_answer = DecisionAnswer {
            choice: Some("high".to_string()),
            probabilities: Some(over_probs),
            ..Default::default()
        };
        let clamped = resolve_choice_answer(&over_answer, &["high", "low"])
            .expect("should clamp probability > 1.0");
        assert_eq!(clamped.value, "high");
        assert!((clamped.confidence - 1.0).abs() < 1e-9);

        let mut neg_probs = BTreeMap::new();
        neg_probs.insert("low".to_string(), -0.25);
        let neg_answer = DecisionAnswer {
            choice: Some("low".to_string()),
            probabilities: Some(neg_probs),
            ..Default::default()
        };
        let clamped_neg = resolve_choice_answer(&neg_answer, &["high", "low"])
            .expect("should clamp negative probability");
        assert_eq!(clamped_neg.value, "low");
        assert!(clamped_neg.confidence.abs() < 1e-9);

        // String confidence labels mapped properly when probabilities absent
        for (label, expected) in [("high", 0.85), ("medium", 0.65), ("low", 0.40)] {
            let label_answer = DecisionAnswer {
                choice: Some("medium".to_string()),
                confidence: Some(ConfidenceValue::Label(label.to_string())),
                ..Default::default()
            };
            let res = resolve_choice_answer(&label_answer, &["high", "medium", "low"])
                .expect("should map qualitative confidence label");
            assert_eq!(res.value, "medium");
            assert!((res.confidence - expected).abs() < 1e-9);
        }

        // Deterministic tie-breaking by key order
        let mut tie_probs = BTreeMap::new();
        tie_probs.insert("sev2".to_string(), 0.5);
        tie_probs.insert("sev1".to_string(), 0.5);
        let tie_answer = DecisionAnswer {
            probabilities: Some(tie_probs),
            ..Default::default()
        };
        let tie_res = resolve_choice_answer(&tie_answer, &["sev2", "sev1"])
            .expect("should break ties deterministically by key order");
        assert_eq!(tie_res.value, "sev1");
        assert!((tie_res.confidence - 0.5).abs() < 1e-9);
    }

    #[test]
    fn decision_wire_types_serialize_and_deserialize_tolerantly() {
        let mut choice_criteria = BTreeMap::new();
        choice_criteria.insert("urgent".to_string(), "Outage".to_string());
        let q_choice = DecisionQuestion::Choice {
            instructions: "Pick priority".to_string(),
            criteria: choice_criteria,
        };
        let q_score = DecisionQuestion::Score {
            instructions: "Rate clarity".to_string(),
            criteria: vec!["Clear steps".to_string()],
        };
        let q_noul = DecisionQuestion::Noul {
            instructions: "Is duplicate?".to_string(),
        };

        assert_eq!(serde_json::to_value(&q_choice).unwrap()["type"], "choice");
        assert_eq!(serde_json::to_value(&q_score).unwrap()["type"], "score");
        assert_eq!(serde_json::to_value(&q_noul).unwrap()["type"], "noul");

        let raw = r#"{
            "answers": {
                "dup": { "noul": 0.77, "confidence": 0.8 },
                "ms_dup": { "probability": 0.61, "confidence": "medium" },
                "rubric": { "score": 4.0, "legend": "Good" }
            }
        }"#;
        let parsed: DecisionResponse = serde_json::from_str(raw).expect("parse tolerant response");
        assert_eq!(parsed.answers["dup"].noul, Some(0.77));
        assert_eq!(
            parsed.answers["dup"].confidence,
            Some(ConfidenceValue::Numeric(0.8))
        );
        assert_eq!(parsed.answers["ms_dup"].probability, Some(0.61));
        assert_eq!(
            parsed.answers["ms_dup"].confidence,
            Some(ConfidenceValue::Label("medium".to_string()))
        );
        assert_eq!(parsed.answers["rubric"].score, Some(4.0));
        assert_eq!(parsed.answers["rubric"].legend.as_deref(), Some("Good"));
    }
}
