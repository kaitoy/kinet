//! Minimal async SMTP server that relays authenticated messages to Resend's HTTPS API.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tracing::{debug, warn};

use crate::mime::parse_message_to_resend;
use crate::resend::ResendClient;

/// Maximum number of `RCPT TO` recipients accepted in a single SMTP transaction.
const MAX_RECIPIENTS: usize = 50;

/// Runtime limits for the local SMTP bridge server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerConfig {
    /// Maximum number of concurrent SMTP client connections.
    pub max_connections: usize,
    /// Maximum allowed RFC 5322 message size in bytes during `DATA`.
    pub max_message_bytes: usize,
    /// Maximum allowed single SMTP command/header line length in bytes.
    pub max_line_bytes: usize,
    /// Idle timeout for waiting on the next client command or `DATA` line.
    pub idle_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            max_connections: 16,
            max_message_bytes: 1_048_576,
            max_line_bytes: 8_192,
            idle_timeout: Duration::from_secs(60),
        }
    }
}

/// Serve local SMTP connections on `listener` until cancelled or an unrecoverable accept error occurs.
pub async fn serve(
    listener: TcpListener,
    client: Arc<ResendClient>,
    config: ServerConfig,
) -> io::Result<()> {
    let permits = Arc::new(Semaphore::new(config.max_connections.max(1)));

    loop {
        let (mut stream, peer) = listener.accept().await?;
        let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
            warn!(%peer, "rejecting SMTP connection: max_connections reached");
            let _ = stream
                .write_all(b"421 4.3.2 Too many concurrent connections\r\n")
                .await;
            let _ = stream.shutdown().await;
            continue;
        };

        let client_clone = Arc::clone(&client);
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(err) = handle_connection(stream, client_clone, config).await {
                debug!(%peer, error = %err, "SMTP session ended with error");
            }
        });
    }
}

/// Probe a local SMTP listener at `addr` by verifying its `220` greeting and sending `QUIT`.
pub async fn run_healthcheck(addr: &str, probe_timeout: Duration) -> Result<(), String> {
    let work = async {
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|err| format!("connect failed: {err}"))?;
        let mut reader = BufReader::new(stream);
        let mut greeting = String::new();
        reader
            .read_line(&mut greeting)
            .await
            .map_err(|err| format!("failed to read greeting: {err}"))?;
        if !greeting.starts_with("220 ") {
            return Err(format!("unexpected greeting: {}", greeting.trim()));
        }
        let mut stream = reader.into_inner();
        stream
            .write_all(b"QUIT\r\n")
            .await
            .map_err(|err| format!("failed to send QUIT: {err}"))?;
        let _ = stream.shutdown().await;
        Ok(())
    };

    timeout(probe_timeout, work)
        .await
        .map_err(|_| "healthcheck timed out".to_string())?
}

struct SessionState {
    api_key: Option<String>,
    mail_from: Option<String>,
    rcpt_to: Vec<String>,
}

impl SessionState {
    fn new() -> Self {
        Self {
            api_key: None,
            mail_from: None,
            rcpt_to: Vec::new(),
        }
    }

    fn reset_transaction(&mut self) {
        self.mail_from = None;
        self.rcpt_to.clear();
    }
}

enum LineRead {
    Line(Vec<u8>),
    TooLong,
    Eof,
}

async fn read_bounded_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    max_bytes: usize,
    idle_timeout: Duration,
) -> io::Result<LineRead> {
    let mut line = Vec::new();
    let mut exceeded = false;

    loop {
        let buf = timeout(idle_timeout, reader.fill_buf())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "SMTP session idle timeout"))??;
        if buf.is_empty() {
            if exceeded {
                return Ok(LineRead::TooLong);
            }
            if line.is_empty() {
                return Ok(LineRead::Eof);
            }
            strip_crlf(&mut line);
            return Ok(LineRead::Line(line));
        }

        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            if !exceeded {
                if line.len() + pos + 1 > max_bytes {
                    exceeded = true;
                } else {
                    line.extend_from_slice(&buf[..=pos]);
                }
            }
            reader.consume(pos + 1);
            if exceeded {
                return Ok(LineRead::TooLong);
            }
            strip_crlf(&mut line);
            return Ok(LineRead::Line(line));
        }

        let len = buf.len();
        if !exceeded {
            if line.len() + len > max_bytes {
                exceeded = true;
                line.clear();
            } else {
                line.extend_from_slice(buf);
            }
        }
        reader.consume(len);

        // Stop draining immediately if a peer floods bytes without a newline.
        if exceeded {
            return Ok(LineRead::TooLong);
        }
    }
}

fn strip_crlf(buf: &mut Vec<u8>) {
    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
}

async fn write_reply(reader: &mut BufReader<TcpStream>, reply: &[u8]) -> io::Result<()> {
    reader.get_mut().write_all(reply).await?;
    reader.get_mut().flush().await
}

async fn handle_connection(
    stream: TcpStream,
    client: Arc<ResendClient>,
    config: ServerConfig,
) -> io::Result<()> {
    let mut reader = BufReader::new(stream);
    let mut state = SessionState::new();

    write_reply(&mut reader, b"220 resend-smtp-bridge ESMTP\r\n").await?;

    loop {
        let raw_line =
            match read_bounded_line(&mut reader, config.max_line_bytes, config.idle_timeout).await?
            {
                LineRead::Line(line) => line,
                LineRead::TooLong => {
                    write_reply(&mut reader, b"500 5.5.2 Line too long\r\n").await?;
                    break;
                }
                LineRead::Eof => break,
            };

        let line = String::from_utf8_lossy(&raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            write_reply(&mut reader, b"500 5.5.2 Empty command\r\n").await?;
            continue;
        }

        let (verb_raw, arg) = match trimmed.split_once(char::is_whitespace) {
            Some((v, rest)) => (v, rest.trim()),
            None => (trimmed, ""),
        };
        let verb = verb_raw.to_ascii_uppercase();

        match verb.as_str() {
            "EHLO" => {
                state.reset_transaction();
                let resp = format!(
                    "250-resend-smtp-bridge\r\n250-AUTH PLAIN LOGIN\r\n250-8BITMIME\r\n250-SIZE {}\r\n250 OK\r\n",
                    config.max_message_bytes
                );
                write_reply(&mut reader, resp.as_bytes()).await?;
            }
            "HELO" => {
                state.reset_transaction();
                write_reply(&mut reader, b"250 resend-smtp-bridge\r\n").await?;
            }
            "AUTH" => {
                handle_auth(&mut reader, &mut state, arg, config).await?;
            }
            "MAIL" => {
                if state.api_key.is_none() {
                    write_reply(&mut reader, b"530 5.7.0 Authentication required\r\n").await?;
                    continue;
                }
                match parse_address_param(arg, "FROM:") {
                    Some(addr) => {
                        state.reset_transaction();
                        state.mail_from = Some(addr);
                        write_reply(&mut reader, b"250 2.1.0 OK\r\n").await?;
                    }
                    None => {
                        write_reply(&mut reader, b"501 5.5.4 Syntax: MAIL FROM:<address>\r\n")
                            .await?;
                    }
                }
            }
            "RCPT" => {
                if state.api_key.is_none() {
                    write_reply(&mut reader, b"530 5.7.0 Authentication required\r\n").await?;
                    continue;
                }
                if state.mail_from.is_none() {
                    write_reply(&mut reader, b"503 5.5.1 Need MAIL command\r\n").await?;
                    continue;
                }
                if state.rcpt_to.len() >= MAX_RECIPIENTS {
                    write_reply(&mut reader, b"452 4.5.3 Too many recipients\r\n").await?;
                    continue;
                }
                match parse_address_param(arg, "TO:") {
                    Some(addr) if !addr.is_empty() => {
                        state.rcpt_to.push(addr);
                        write_reply(&mut reader, b"250 2.1.5 OK\r\n").await?;
                    }
                    _ => {
                        write_reply(&mut reader, b"501 5.5.4 Syntax: RCPT TO:<address>\r\n")
                            .await?;
                    }
                }
            }
            "DATA" => {
                if state.api_key.is_none() {
                    write_reply(&mut reader, b"530 5.7.0 Authentication required\r\n").await?;
                    continue;
                }
                if state.mail_from.is_none() || state.rcpt_to.is_empty() {
                    write_reply(&mut reader, b"503 5.5.1 Bad sequence of commands\r\n").await?;
                    continue;
                }
                handle_data(&mut reader, &mut state, &client, config).await?;
            }
            "RSET" => {
                state.reset_transaction();
                write_reply(&mut reader, b"250 2.0.0 OK\r\n").await?;
            }
            "NOOP" => {
                write_reply(&mut reader, b"250 2.0.0 OK\r\n").await?;
            }
            "QUIT" => {
                write_reply(&mut reader, b"221 2.0.0 Bye\r\n").await?;
                break;
            }
            _ => {
                write_reply(&mut reader, b"502 5.5.1 Command not implemented\r\n").await?;
            }
        }
    }

    let _ = reader.into_inner().shutdown().await;
    Ok(())
}

async fn handle_auth(
    reader: &mut BufReader<TcpStream>,
    state: &mut SessionState,
    arg: &str,
    config: ServerConfig,
) -> io::Result<()> {
    let (mech_raw, initial) = match arg.split_once(char::is_whitespace) {
        Some((m, rest)) => (m, Some(rest.trim())),
        None => (arg, None),
    };
    let mech = mech_raw.to_ascii_uppercase();

    match mech.as_str() {
        "PLAIN" => {
            let b64 = match initial.filter(|s| !s.is_empty()) {
                Some(v) => v.to_string(),
                None => {
                    write_reply(reader, b"334 \r\n").await?;
                    match read_bounded_line(reader, config.max_line_bytes, config.idle_timeout)
                        .await?
                    {
                        LineRead::Line(bytes) => String::from_utf8_lossy(&bytes).trim().to_string(),
                        LineRead::TooLong => {
                            write_reply(reader, b"500 5.5.2 Line too long\r\n").await?;
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "oversized AUTH PLAIN line",
                            ));
                        }
                        LineRead::Eof => return Ok(()),
                    }
                }
            };
            if b64 == "*" {
                write_reply(reader, b"501 5.7.0 Authentication cancelled\r\n").await?;
                return Ok(());
            }
            match decode_auth_plain_password(&b64) {
                Some(password) => {
                    state.api_key = Some(password);
                    write_reply(reader, b"235 2.7.0 Authentication successful\r\n").await?;
                }
                None => {
                    write_reply(reader, b"535 5.7.8 Authentication credentials invalid\r\n")
                        .await?;
                }
            }
        }
        "LOGIN" => {
            if initial.filter(|s| !s.is_empty()).is_none() {
                write_reply(reader, b"334 VXNlcm5hbWU6\r\n").await?;
                match read_bounded_line(reader, config.max_line_bytes, config.idle_timeout).await? {
                    LineRead::Line(bytes) => {
                        if bytes.as_slice() == b"*" {
                            write_reply(reader, b"501 5.7.0 Authentication cancelled\r\n").await?;
                            return Ok(());
                        }
                    }
                    LineRead::TooLong => {
                        write_reply(reader, b"500 5.5.2 Line too long\r\n").await?;
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "oversized AUTH LOGIN username line",
                        ));
                    }
                    LineRead::Eof => return Ok(()),
                }
            }

            write_reply(reader, b"334 UGFzc3dvcmQ6\r\n").await?;
            let pass_b64 = match read_bounded_line(
                reader,
                config.max_line_bytes,
                config.idle_timeout,
            )
            .await?
            {
                LineRead::Line(bytes) => String::from_utf8_lossy(&bytes).trim().to_string(),
                LineRead::TooLong => {
                    write_reply(reader, b"500 5.5.2 Line too long\r\n").await?;
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "oversized AUTH LOGIN password line",
                    ));
                }
                LineRead::Eof => return Ok(()),
            };
            if pass_b64 == "*" {
                write_reply(reader, b"501 5.7.0 Authentication cancelled\r\n").await?;
                return Ok(());
            }
            match decode_base64_password(&pass_b64) {
                Some(password) => {
                    state.api_key = Some(password);
                    write_reply(reader, b"235 2.7.0 Authentication successful\r\n").await?;
                }
                None => {
                    write_reply(reader, b"535 5.7.8 Authentication credentials invalid\r\n")
                        .await?;
                }
            }
        }
        _ => {
            write_reply(reader, b"504 5.5.4 Unrecognized authentication type\r\n").await?;
        }
    }

    Ok(())
}

fn decode_auth_plain_password(b64: &str) -> Option<String> {
    let decoded = BASE64_STANDARD.decode(b64).ok()?;
    let mut parts = decoded.split(|&b| b == 0);
    let _authzid = parts.next()?;
    let _authcid = parts.next()?;
    let passwd_bytes = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let password = String::from_utf8(passwd_bytes.to_vec()).ok()?;
    (!password.trim().is_empty()).then_some(password)
}

fn decode_base64_password(b64: &str) -> Option<String> {
    let decoded = BASE64_STANDARD.decode(b64).ok()?;
    let password = String::from_utf8(decoded).ok()?;
    (!password.trim().is_empty()).then_some(password)
}

fn parse_address_param(arg: &str, prefix: &str) -> Option<String> {
    if !arg
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    {
        return None;
    }
    let rest = arg[prefix.len()..].trim_start();
    if let Some(after_open) = rest.strip_prefix('<') {
        let close = after_open.find('>')?;
        Some(after_open[..close].trim().to_string())
    } else {
        let addr = rest.split_whitespace().next().unwrap_or("");
        (!addr.is_empty()).then(|| addr.to_string())
    }
}

async fn handle_data(
    reader: &mut BufReader<TcpStream>,
    state: &mut SessionState,
    client: &ResendClient,
    config: ServerConfig,
) -> io::Result<()> {
    write_reply(reader, b"354 End data with <CR><LF>.<CR><LF>\r\n").await?;

    let mut raw_message = Vec::new();
    let mut oversized = false;
    let mut drained_bytes = 0usize;
    let max_drain_bytes = config.max_message_bytes.saturating_mul(2).max(65_536);

    loop {
        let line =
            match read_bounded_line(reader, config.max_line_bytes, config.idle_timeout).await? {
                LineRead::Line(bytes) => bytes,
                LineRead::TooLong => {
                    state.reset_transaction();
                    write_reply(
                        reader,
                        b"552 5.3.4 Message line exceeds fixed maximum length\r\n",
                    )
                    .await?;
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "oversized DATA line",
                    ));
                }
                LineRead::Eof => {
                    state.reset_transaction();
                    return Ok(());
                }
            };

        if line.as_slice() == b"." {
            break;
        }

        // RFC 5321 section 4.5.2 dot-unstuffing.
        let content = line.strip_prefix(b".").unwrap_or(line.as_slice());

        if !oversized {
            let next_len = raw_message.len() + content.len() + 2;
            if next_len > config.max_message_bytes {
                oversized = true;
                raw_message.clear();
            } else {
                raw_message.extend_from_slice(content);
                raw_message.extend_from_slice(b"\r\n");
            }
        } else {
            drained_bytes += content.len() + 2;
            if drained_bytes > max_drain_bytes {
                state.reset_transaction();
                write_reply(
                    reader,
                    b"552 5.3.4 Message size exceeds fixed maximum message size\r\n",
                )
                .await?;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "oversized DATA stream exceeded drain cap",
                ));
            }
        }
    }

    let envelope_from = state.mail_from.take().unwrap_or_default();
    let envelope_to = std::mem::take(&mut state.rcpt_to);

    if oversized {
        write_reply(
            reader,
            b"552 5.3.4 Message size exceeds fixed maximum message size\r\n",
        )
        .await?;
        return Ok(());
    }

    let payload = match parse_message_to_resend(&envelope_from, &envelope_to, &raw_message) {
        Ok(payload) => payload,
        Err(err) => {
            let reply = format!("550 5.6.0 Invalid message: {}\r\n", err.0);
            write_reply(reader, reply.as_bytes()).await?;
            return Ok(());
        }
    };

    let Some(api_key) = state.api_key.as_deref() else {
        write_reply(reader, b"530 5.7.0 Authentication required\r\n").await?;
        return Ok(());
    };

    let response = client.send(api_key, &payload).await;
    write_reply(reader, response.format_line().as_bytes()).await
}
