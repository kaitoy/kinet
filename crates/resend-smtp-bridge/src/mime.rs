//! RFC 5322 / MIME message parsing and conversion to Resend HTTP API payloads.

use std::collections::BTreeMap;
use std::fmt;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::Serialize;

/// JSON request payload sent to Resend's `POST /emails` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResendEmailRequest {
    /// Sender address (and optional display name), e.g. `Kinet Demo <noreply@example.com>`.
    pub from: String,
    /// One or more recipient email addresses from the SMTP envelope (`RCPT TO`).
    pub to: Vec<String>,
    /// Decoded UTF-8 subject line.
    pub subject: String,
    /// Plain-text email body when the MIME content type is not HTML.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// HTML email body when the MIME content type is `text/html`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// Optional `Reply-To` address header.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// Optional custom headers (such as `In-Reply-To` and `References`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
}

/// Error returned when a raw SMTP message cannot be converted into a [`ResendEmailRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MimeError(pub String);

impl fmt::Display for MimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MimeError {}

/// Decode RFC 2047 encoded-words (`=?charset?B|Q?...?=`) inside a header value.
///
/// Discards linear whitespace strictly between two consecutive valid encoded-words per
/// RFC 2047 section 6.2, while preserving whitespace adjacent to literal text.
pub fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut prev_was_encoded = false;

    while !rest.is_empty() {
        let Some(start) = rest.find("=?") else {
            out.push_str(rest);
            break;
        };

        let prefix = &rest[..start];
        let after_marker = &rest[start..];

        if let Some((decoded, consumed)) = parse_encoded_word(after_marker) {
            if !(prev_was_encoded && prefix.bytes().all(|b| b == b' ' || b == b'\t')) {
                out.push_str(prefix);
            }
            out.push_str(&decoded);
            rest = &after_marker[consumed..];
            prev_was_encoded = true;
        } else {
            out.push_str(prefix);
            out.push_str("=?");
            rest = &after_marker[2..];
            prev_was_encoded = false;
        }
    }

    out
}

fn parse_encoded_word(input: &str) -> Option<(String, usize)> {
    let body = input.strip_prefix("=?")?;
    let q1 = body.find('?')?;
    let charset = &body[..q1];
    if charset.is_empty() || charset.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }

    let after_q1 = &body[q1 + 1..];
    let q2 = after_q1.find('?')?;
    let encoding = &after_q1[..q2];
    if encoding.len() != 1 {
        return None;
    }

    let after_q2 = &after_q1[q2 + 1..];
    let end = after_q2.find("?=")?;
    let encoded_text = &after_q2[..end];
    if encoded_text.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }

    let raw_bytes = match encoding.as_bytes()[0].to_ascii_uppercase() {
        b'B' => BASE64_STANDARD.decode(encoded_text).ok()?,
        b'Q' => decode_q_encoding(encoded_text),
        _ => return None,
    };

    let decoded = decode_charset_bytes(charset, &raw_bytes);
    let consumed = 2 + q1 + 1 + q2 + 1 + end + 2;
    Some((decoded, consumed))
}

fn decode_q_encoding(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            b'=' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'=');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn decode_charset_bytes(charset: &str, bytes: &[u8]) -> String {
    // Strip optional RFC 2231 language tag (`utf-8*en` -> `utf-8`).
    let base = charset.split('*').next().unwrap_or(charset);
    if base.eq_ignore_ascii_case("iso-8859-1") || base.eq_ignore_ascii_case("latin1") {
        bytes.iter().map(|&b| char::from(b)).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Parse a raw RFC 5322 / MIME email message into a [`ResendEmailRequest`].
pub fn parse_message_to_resend(
    envelope_from: &str,
    envelope_to: &[String],
    raw_message: &[u8],
) -> Result<ResendEmailRequest, MimeError> {
    let recipients: Vec<String> = envelope_to
        .iter()
        .map(|addr| addr.trim().to_string())
        .filter(|addr| !addr.is_empty())
        .collect();
    if recipients.is_empty() {
        return Err(MimeError("missing SMTP recipient".to_string()));
    }

    let (header_bytes, body_bytes) = split_headers_and_body(raw_message);
    let headers_map = parse_headers(&String::from_utf8_lossy(header_bytes));

    let from = headers_map
        .get("from")
        .map(|val| decode_rfc2047(val).trim().to_string())
        .filter(|val| !val.is_empty())
        .or_else(|| {
            let trimmed = envelope_from.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
        .ok_or_else(|| MimeError("missing sender address".to_string()))?;

    let subject = headers_map
        .get("subject")
        .map(|val| decode_rfc2047(val).trim().to_string())
        .unwrap_or_default();

    let reply_to = headers_map
        .get("reply-to")
        .map(|val| decode_rfc2047(val).trim().to_string())
        .filter(|val| !val.is_empty());

    let mut custom_headers = BTreeMap::new();
    for (lookup_key, canonical_name) in
        [("in-reply-to", "In-Reply-To"), ("references", "References")]
    {
        if let Some(val) = headers_map
            .get(lookup_key)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
        {
            custom_headers.insert(canonical_name.to_string(), val.to_string());
        }
    }

    let content_type = headers_map
        .get("content-type")
        .map(|v| v.as_str())
        .unwrap_or("text/plain; charset=utf-8");
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or("text/plain")
        .trim()
        .to_ascii_lowercase();
    let charset = extract_charset(content_type).unwrap_or("utf-8");

    let transfer_encoding = headers_map
        .get("content-transfer-encoding")
        .map(|v| v.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "7bit".to_string());

    let decoded_body_bytes = decode_transfer_encoding(&transfer_encoding, body_bytes)?;
    let decoded_body = decode_charset_bytes(charset, &decoded_body_bytes);

    let (text, html) = if media_type == "text/html" {
        (None, Some(decoded_body))
    } else {
        (Some(decoded_body), None)
    };

    Ok(ResendEmailRequest {
        from,
        to: recipients,
        subject,
        text,
        html,
        reply_to,
        headers: (!custom_headers.is_empty()).then_some(custom_headers),
    })
}

fn split_headers_and_body(raw: &[u8]) -> (&[u8], &[u8]) {
    if let Some(rest) = raw.strip_prefix(b"\r\n") {
        return (&[], rest);
    }
    if let Some(rest) = raw.strip_prefix(b"\n") {
        return (&[], rest);
    }

    let crlf_pos = raw.windows(4).position(|w| w == b"\r\n\r\n");
    let lf_pos = raw.windows(2).position(|w| w == b"\n\n");

    match (crlf_pos, lf_pos) {
        (Some(c), Some(l)) if c <= l => (&raw[..c], &raw[c + 4..]),
        (Some(_), Some(l)) => (&raw[..l], &raw[l + 2..]),
        (Some(c), None) => (&raw[..c], &raw[c + 4..]),
        (None, Some(l)) => (&raw[..l], &raw[l + 2..]),
        (None, None) => (raw, &[]),
    }
}

fn parse_headers(header_block: &str) -> BTreeMap<String, String> {
    let mut unfolded: Vec<String> = Vec::new();
    for raw_line in header_block.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(prev) = unfolded.last_mut() {
                prev.push(' ');
                prev.push_str(line.trim_start_matches([' ', '\t']));
            }
        } else if !line.is_empty() {
            unfolded.push(line.to_string());
        }
    }

    let mut map = BTreeMap::new();
    for line in unfolded {
        if let Some((name, value)) = line.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            let val = value.trim().to_string();
            map.entry(key).or_insert(val);
        }
    }
    map
}

fn extract_charset(content_type: &str) -> Option<&str> {
    for param in content_type.split(';').skip(1) {
        let Some((k, v)) = param.split_once('=') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case("charset") {
            let trimmed = v.trim().trim_matches('"');
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn decode_transfer_encoding(encoding: &str, body: &[u8]) -> Result<Vec<u8>, MimeError> {
    match encoding {
        "base64" => {
            let compact: Vec<u8> = body
                .iter()
                .copied()
                .filter(|b| !b.is_ascii_whitespace())
                .collect();
            BASE64_STANDARD
                .decode(compact)
                .map_err(|err| MimeError(format!("invalid base64 body: {err}")))
        }
        "quoted-printable" => Ok(decode_quoted_printable(body)),
        _ => Ok(body.to_vec()),
    }
}

fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'=' {
            if i + 2 < input.len() && input[i + 1] == b'\r' && input[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < input.len() && input[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < input.len() {
                if let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_utf8_message_with_threading_headers() {
        let raw = concat!(
            "From: Kinet Demo <noreply@kinet-demo.kaitoy.xyz>\r\n",
            "To: alice@example.com\r\n",
            "Subject: Confirm your kinet sign-up\r\n",
            "Message-ID: <signup-1@kinet-demo.kaitoy.xyz>\r\n",
            "In-Reply-To: <ticket-1@kinet-demo.kaitoy.xyz>\r\n",
            "References: <root@kinet-demo.kaitoy.xyz>\r\n",
            " <ticket-1@kinet-demo.kaitoy.xyz>\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Transfer-Encoding: 7bit\r\n",
            "\r\n",
            "Hello!\r\nSecond line.\r\n",
        );
        let req = parse_message_to_resend(
            "noreply@kinet-demo.kaitoy.xyz",
            &["alice@example.com".to_string()],
            raw.as_bytes(),
        )
        .expect("should parse");

        assert_eq!(req.from, "Kinet Demo <noreply@kinet-demo.kaitoy.xyz>");
        assert_eq!(req.to, vec!["alice@example.com"]);
        assert_eq!(req.subject, "Confirm your kinet sign-up");
        assert_eq!(req.text.as_deref(), Some("Hello!\r\nSecond line.\r\n"));
        assert_eq!(req.html, None);
        let headers = req.headers.expect("threading headers expected");
        assert_eq!(
            headers.get("In-Reply-To").map(String::as_str),
            Some("<ticket-1@kinet-demo.kaitoy.xyz>")
        );
        assert_eq!(
            headers.get("References").map(String::as_str),
            Some("<root@kinet-demo.kaitoy.xyz> <ticket-1@kinet-demo.kaitoy.xyz>")
        );
        assert!(!headers.contains_key("Message-ID"));
    }

    #[test]
    fn decodes_adjacent_folded_rfc2047_japanese_subject_and_quoted_printable_body() {
        let raw = concat!(
            "From: =?utf-8?B?44Kt44ON44OD44OI?= <noreply@example.com>\r\n",
            "Subject: =?utf-8?B?W0lOQy0xXSDml6XmnKzoqp4=?=\r\n",
            " =?utf-8?B?44Gu44OG44K544OIIQ==?=\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "=E3=81=93=E3=82=93=E3=81=AB=E3=81=A1=E3=81=AF=\r\n",
            "=E4=B8=96=E7=95=8C=20ok\r\n",
        );
        let req = parse_message_to_resend(
            "noreply@example.com",
            &["bob@example.com".to_string()],
            raw.as_bytes(),
        )
        .expect("should parse");

        assert_eq!(req.from, "キネット <noreply@example.com>");
        assert_eq!(req.subject, "[INC-1] 日本語のテスト!");
        assert_eq!(req.text.as_deref(), Some("こんにちは世界 ok\r\n"));
    }

    #[test]
    fn decodes_rfc2047_q_encoding_and_preserves_literal_spaces() {
        assert_eq!(
            decode_rfc2047("Re: =?UTF-8?Q?Hello_World?= !"),
            "Re: Hello World !"
        );
        assert_eq!(
            decode_rfc2047("=?utf-8?Q?foo?=   =?utf-8?Q?bar?="),
            "foobar"
        );
    }

    #[test]
    fn decodes_base64_and_html_and_falls_back_to_envelope_from() {
        let raw = concat!(
            "Subject: HTML test\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "PHA+SGk8L3A+\r\n",
        );
        let req = parse_message_to_resend(
            "sender@example.com",
            &["rcpt@example.com".to_string()],
            raw.as_bytes(),
        )
        .expect("should parse");

        assert_eq!(req.from, "sender@example.com");
        assert_eq!(req.text, None);
        assert_eq!(req.html.as_deref(), Some("<p>Hi</p>"));
    }

    #[test]
    fn rejects_empty_sender_or_recipients() {
        let err =
            parse_message_to_resend("", &["a@example.com".to_string()], b"Subject: x\r\n\r\nhi")
                .expect_err("missing sender should fail");
        assert!(err.0.contains("sender"));

        let err = parse_message_to_resend("a@example.com", &[], b"Subject: x\r\n\r\nhi")
            .expect_err("missing recipients should fail");
        assert!(err.0.contains("recipient"));
    }
}
