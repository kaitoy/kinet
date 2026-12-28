//! Lightweight SMTP-to-Resend HTTPS bridge library.
//!
//! Accepts local SMTP connections from `kinet-api` over a private Docker network,
//! decodes RFC 5322 / MIME plain-text messages, and forwards them to Resend's
//! IPv6-capable HTTPS API (`https://api.resend.com/emails`).

pub mod mime;
pub mod resend;
pub mod smtp;
