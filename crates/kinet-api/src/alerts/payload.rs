//! Reads the webhook payloads of monitoring tools into [`Alert`]s.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use super::AlertSource;

/// Most alerts accepted in one request.
const MAX_ALERTS: usize = 1000;
const MAX_FINGERPRINT_CHARS: usize = 500;

/// One alert, whichever tool sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Alert {
    /// Identifies the alert across its notifications.
    pub fingerprint: String,
    /// Whether the problem is over, rather than firing.
    pub resolved: bool,
    pub title: String,
    pub description: String,
    /// In lower case.
    pub severity: Option<String>,
    pub service: Option<String>,
    pub detected_at: Option<DateTime<Utc>>,
    /// Page about the alert, an `http(s)` URL.
    pub url: Option<String>,
}

/// An alert that could not be read: its fingerprint, if that much is known, and why.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unreadable {
    pub fingerprint: Option<String>,
    pub reason: String,
}

/// Read a request body. Unreadable alerts do not affect the others.
///
/// # Errors
/// The reason when the body as a whole is not what `source` sends.
pub(crate) fn parse(
    source: AlertSource,
    body: &[u8],
) -> Result<Vec<Result<Alert, Unreadable>>, String> {
    let mut payload: Value =
        serde_json::from_slice(body).map_err(|err| format!("the body is not JSON: {err}"))?;
    strip_nul(&mut payload);
    if !payload.is_object() {
        return Err("the body must be a JSON object".to_string());
    }
    let alerts = match (source, payload.get_mut("alerts").map(Value::take)) {
        (AlertSource::Datadog, _) | (AlertSource::Generic, None) => vec![payload],
        (_, Some(Value::Array(alerts))) => alerts,
        _ => return Err("the body must have an `alerts` array".to_string()),
    };
    if alerts.len() > MAX_ALERTS {
        return Err(format!("at most {MAX_ALERTS} alerts are accepted at once"));
    }
    Ok(alerts
        .into_iter()
        .map(|alert| {
            let fingerprint = ["fingerprint", "dedup_key", "aggreg_key"]
                .iter()
                .find_map(|key| alert.get(key)?.as_str())
                .map(|raw| raw.chars().take(MAX_FINGERPRINT_CHARS).collect());
            let read = match source {
                AlertSource::Alertmanager | AlertSource::Grafana => read_as(alert, prometheus),
                AlertSource::Datadog => read_as(alert, datadog),
                AlertSource::Generic => read_as(alert, generic),
            };
            read.and_then(check).map_err(|reason| Unreadable {
                fingerprint,
                reason,
            })
        })
        .collect())
}

/// PostgreSQL cannot store NUL characters. Nobody is there to correct an alert, so it does without
/// them instead of being refused.
fn strip_nul(value: &mut Value) {
    match value {
        Value::String(text) => text.retain(|c| c != '\0'),
        Value::Array(items) => items.iter_mut().for_each(strip_nul),
        Value::Object(map) => map.values_mut().for_each(strip_nul),
        _ => {}
    }
}

fn read_as<T: for<'de> Deserialize<'de>>(
    alert: Value,
    convert: fn(T) -> Result<Alert, String>,
) -> Result<Alert, String> {
    serde_json::from_value(alert)
        .map_err(|err| err.to_string())
        .and_then(convert)
}

fn check(mut alert: Alert) -> Result<Alert, String> {
    alert.fingerprint = alert.fingerprint.trim().to_string();
    if alert.fingerprint.is_empty() {
        return Err("the alert has no fingerprint".to_string());
    }
    if alert.fingerprint.chars().count() > MAX_FINGERPRINT_CHARS {
        return Err(format!(
            "the fingerprint is longer than {MAX_FINGERPRINT_CHARS} characters"
        ));
    }
    alert.severity = filled(alert.severity).map(|severity| severity.to_lowercase());
    alert.service = filled(alert.service);
    alert.url =
        filled(alert.url).filter(|url| url.starts_with("https://") || url.starts_with("http://"));
    Ok(alert)
}

/// The trimmed text, unless nothing is left.
fn filled(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn parse_time(text: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text?).ok().map(Into::into)
}

/// Alert of Prometheus Alertmanager. Grafana sends the same and a few more fields.
#[derive(Deserialize)]
struct PrometheusAlert {
    status: String,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
    #[serde(default, rename = "startsAt")]
    starts_at: Option<String>,
    #[serde(default, rename = "generatorURL")]
    generator_url: Option<String>,
    fingerprint: String,
}

fn prometheus(alert: PrometheusAlert) -> Result<Alert, String> {
    let label = |key: &str| filled(alert.labels.get(key).cloned());
    let annotation = |key: &str| filled(alert.annotations.get(key).cloned());
    let labels: String = alert
        .labels
        .iter()
        .map(|(key, value)| format!("\n{key}: {value}"))
        .collect();
    let labels = format!("Labels:{labels}");
    let text = annotation("description").or_else(|| annotation("message"));
    Ok(Alert {
        resolved: is_resolved(&alert.status)?,
        title: annotation("summary")
            .or_else(|| label("alertname"))
            .unwrap_or_default(),
        description: match text {
            Some(text) => format!("{text}\n\n{labels}"),
            None => labels,
        },
        severity: label("severity"),
        service: label("service").or_else(|| label("job")),
        detected_at: parse_time(alert.starts_at.as_deref()),
        url: alert.generator_url,
        fingerprint: alert.fingerprint,
    })
}

fn is_resolved(status: &str) -> Result<bool, String> {
    match status.trim().to_lowercase().as_str() {
        "firing" => Ok(false),
        "resolved" => Ok(true),
        _ => Err(format!(
            "the status must be `firing` or `resolved`, not `{status}`"
        )),
    }
}

/// Payload that the manual tells Datadog admins to configure.
#[derive(Deserialize)]
struct DatadogAlert {
    aggreg_key: String,
    transition: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    alert_type: Option<String>,
    #[serde(default)]
    hostname: Option<String>,
    #[serde(default)]
    tags: String,
    /// Milliseconds since the epoch, as text since Datadog fills in variables as text.
    #[serde(default)]
    date: String,
    #[serde(default)]
    link: Option<String>,
}

fn datadog(alert: DatadogAlert) -> Result<Alert, String> {
    let transition = alert.transition.trim();
    if transition.is_empty() {
        return Err("the alert has no transition".to_string());
    }
    let service = alert
        .tags
        .split(',')
        .find_map(|tag| tag.trim().strip_prefix("service:"))
        .map(str::to_string);
    Ok(Alert {
        // Everything else (Triggered, Re-Triggered, Warn, No Data, Renotify, ...) is a problem.
        resolved: transition.eq_ignore_ascii_case("recovered"),
        title: alert.title,
        description: alert.message,
        // Monitors without a priority leave it empty.
        severity: filled(alert.priority).or(alert.alert_type),
        service: filled(service).or(alert.hostname),
        detected_at: alert
            .date
            .trim()
            .parse()
            .ok()
            .and_then(DateTime::from_timestamp_millis),
        url: alert.link,
        fingerprint: alert.aggreg_key,
    })
}

/// Alert of any other tool, in kinet's own format.
#[derive(Deserialize)]
struct GenericAlert {
    #[serde(alias = "dedup_key")]
    fingerprint: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    service: Option<String>,
    #[serde(default)]
    detected_at: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

fn generic(alert: GenericAlert) -> Result<Alert, String> {
    let resolved = is_resolved(alert.status.as_deref().unwrap_or("firing"))?;
    if !resolved && alert.title.trim().is_empty() {
        return Err("a firing alert needs a title".to_string());
    }
    Ok(Alert {
        resolved,
        title: alert.title,
        description: alert.description,
        severity: alert.severity,
        service: alert.service,
        detected_at: parse_time(alert.detected_at.as_deref()),
        url: alert.url,
        fingerprint: alert.fingerprint,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn one(source: AlertSource, payload: Value) -> Result<Alert, Unreadable> {
        let mut alerts = parse(source, payload.to_string().as_bytes()).unwrap();
        assert_eq!(alerts.len(), 1);
        alerts.remove(0)
    }

    #[test]
    fn reads_alertmanager_and_grafana() {
        let payload = json!({
            "version": "4", "status": "firing", "receiver": "kinet",
            "alerts": [{
                "status": "firing",
                "labels": { "alertname": "HighLatency", "severity": "Critical", "job": "api" },
                "annotations": { "summary": "p99 is high", "description": "Over 2 s" },
                "startsAt": "2027-01-01T09:00:00.123+09:00",
                "endsAt": "0001-01-01T00:00:00Z",
                "generatorURL": "http://prometheus/graph",
                "fingerprint": "c0ffee",
            }],
        });
        for source in [AlertSource::Alertmanager, AlertSource::Grafana] {
            let alert = one(source, payload.clone()).unwrap();
            assert_eq!(alert.title, "p99 is high");
            assert_eq!(
                alert.description,
                "Over 2 s\n\nLabels:\nalertname: HighLatency\njob: api\nseverity: Critical"
            );
            assert_eq!(alert.severity.as_deref(), Some("critical"));
            assert_eq!(alert.service.as_deref(), Some("api"));
            let detected = alert.detected_at.unwrap().to_rfc3339();
            assert_eq!(detected, "2027-01-01T00:00:00.123+00:00");
            assert!(!alert.resolved);
        }
    }

    #[test]
    fn reads_datadog() {
        let payload = |transition: &str| {
            json!({
                "aggreg_key": "abc", "transition": transition, "title": "[Triggered] Disk",
                "message": "Disk is full", "priority": "", "alert_type": "error",
                "hostname": "db-1", "tags": "env:prod, service:orders",
                "date": "1798761600000", "link": "javascript:alert(1)",
            })
        };
        let alert = one(AlertSource::Datadog, payload("Re-Triggered")).unwrap();
        assert!(!alert.resolved);
        assert_eq!(alert.severity.as_deref(), Some("error"));
        assert_eq!(alert.service.as_deref(), Some("orders"));
        assert!(alert.detected_at.is_some());
        assert_eq!(alert.url, None);
        let recovered = one(AlertSource::Datadog, payload("Recovered")).unwrap();
        assert!(recovered.resolved);
    }

    #[test]
    fn reads_generic_alerts_alone_or_in_a_list() {
        let alert = json!({ "dedup_key": " disk\u{0} ", "title": "Disk full" });
        let single = one(AlertSource::Generic, alert.clone()).unwrap();
        assert_eq!(single.fingerprint, "disk");
        let listed = one(AlertSource::Generic, json!({ "alerts": [alert] })).unwrap();
        assert_eq!(single, listed);
    }

    #[test]
    fn an_unreadable_alert_does_not_affect_the_others() {
        let payload = json!({ "alerts": [
            { "fingerprint": "a", "status": "broken", "title": "A" },
            { "title": "no fingerprint" },
            { "fingerprint": "c" },
            { "fingerprint": "x".repeat(501), "title": "D" },
            { "fingerprint": "e", "title": "E" },
        ]});
        let alerts = parse(AlertSource::Generic, payload.to_string().as_bytes()).unwrap();
        let readable: Vec<bool> = alerts.iter().map(Result::is_ok).collect();
        assert_eq!(readable, [false, false, false, false, true]);
        let first = alerts[0].as_ref().unwrap_err();
        assert_eq!(first.fingerprint.as_deref(), Some("a"));
    }

    #[test]
    fn rejects_bodies_of_another_shape() {
        for body in ["", "nonsense", "[]", "{}", r#"{"alerts":{}}"#] {
            assert!(
                parse(AlertSource::Alertmanager, body.as_bytes()).is_err(),
                "{body}"
            );
        }
    }
}
