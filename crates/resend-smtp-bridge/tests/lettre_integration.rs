use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use lettre::message::header::ContentType;
use lettre::message::{Mailbox, Message};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::PoolConfig;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use resend_smtp_bridge::resend::ResendClient;
use resend_smtp_bridge::smtp::{run_healthcheck, serve, ServerConfig};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
struct CapturedRequest {
    auth_header: String,
    body: Value,
}

#[derive(Debug, Clone)]
struct MockHttpReply {
    status: u16,
    body: String,
}

async fn start_mock_resend(
    replies: Vec<MockHttpReply>,
) -> (String, Arc<Mutex<Vec<CapturedRequest>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("mock addr");
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = Arc::clone(&captured);
    let queue = Arc::new(Mutex::new(VecDeque::from(replies)));

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let captured_inner = Arc::clone(&captured_clone);
            let queue_inner = Arc::clone(&queue);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stream);
                let mut headers = Vec::new();
                let mut content_length = 0usize;
                let mut auth_header = String::new();

                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            content_length = v.trim().parse().unwrap_or(0);
                        } else if k.eq_ignore_ascii_case("authorization") {
                            auth_header = v.trim().to_string();
                        }
                    }
                    headers.push(line);
                }

                let mut body_bytes = vec![0u8; content_length];
                if content_length > 0 {
                    let _ = reader.read_exact(&mut body_bytes).await;
                }
                let body_json: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
                captured_inner.lock().unwrap().push(CapturedRequest {
                    auth_header,
                    body: body_json,
                });

                let reply = queue_inner
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or(MockHttpReply {
                        status: 200,
                        body: r#"{"id":"email_default"}"#.to_string(),
                    });

                let response = format!(
                    "HTTP/1.1 {} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.status,
                    reply.body.len(),
                    reply.body
                );
                let mut sock = reader.into_inner();
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    (format!("http://{addr}/emails"), captured)
}

async fn start_bridge(api_url: String, config: ServerConfig) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind bridge");
    let port = listener.local_addr().expect("bridge addr").port();
    let client = Arc::new(ResendClient::new(api_url, Duration::from_secs(5)).expect("client"));
    tokio::spawn(async move {
        let _ = serve(listener, client, config).await;
    });
    port
}

#[tokio::test(flavor = "current_thread")]
async fn lettre_delivers_plain_and_japanese_emails_over_pooled_connection() {
    let (api_url, captured) = start_mock_resend(vec![
        MockHttpReply {
            status: 200,
            body: r#"{"id":"e1"}"#.to_string(),
        },
        MockHttpReply {
            status: 200,
            body: r#"{"id":"e2"}"#.to_string(),
        },
    ])
    .await;

    let port = start_bridge(api_url, ServerConfig::default()).await;

    let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
        .port(port)
        .credentials(Credentials::new(
            "resend".to_string(),
            "re_secret_key".to_string(),
        ))
        .pool_config(PoolConfig::new())
        .build();

    let email1 = Message::builder()
        .from(Mailbox::new(
            Some("Kinet Demo".to_string()),
            "noreply@kinet-demo.kaitoy.xyz".parse().unwrap(),
        ))
        .to(Mailbox::new(None, "alice@example.com".parse().unwrap()))
        .subject("Confirm your kinet sign-up")
        .header(ContentType::TEXT_PLAIN)
        .body(
            "Hello\n.leading-dot-line\nhttps://kinet-demo.kaitoy.xyz/signup/verify#tok".to_string(),
        )
        .unwrap();

    let email2 = Message::builder()
        .from(Mailbox::new(
            Some("キネット通知".to_string()),
            "noreply@kinet-demo.kaitoy.xyz".parse().unwrap(),
        ))
        .to(Mailbox::new(None, "bob@example.com".parse().unwrap()))
        .subject("[INC-42] 日本語の長い件名テスト：データベース接続エラーの調査について")
        .in_reply_to("<ticket-42@kinet-demo.kaitoy.xyz>".to_string())
        .references("<root@kinet-demo.kaitoy.xyz> <ticket-42@kinet-demo.kaitoy.xyz>".to_string())
        .header(ContentType::TEXT_PLAIN)
        .body("日本語の本文です。\n確認をお願いします。".to_string())
        .unwrap();

    transport
        .send(email1)
        .await
        .expect("first send should succeed");
    transport
        .send(email2)
        .await
        .expect("second pooled send should succeed");

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);

    assert_eq!(reqs[0].auth_header, "Bearer re_secret_key");
    assert_eq!(
        reqs[0].body["from"],
        "\"Kinet Demo\" <noreply@kinet-demo.kaitoy.xyz>"
    );
    assert_eq!(reqs[0].body["to"][0], "alice@example.com");
    assert_eq!(reqs[0].body["subject"], "Confirm your kinet sign-up");
    let text0 = reqs[0].body["text"].as_str().expect("text0");
    assert!(
        text0.contains(".leading-dot-line"),
        "dot-unstuffing failed: {text0:?}"
    );
    assert!(
        !text0.contains("..leading-dot-line"),
        "extra dot remained: {text0:?}"
    );

    assert_eq!(reqs[1].auth_header, "Bearer re_secret_key");
    assert_eq!(
        reqs[1].body["from"],
        "キネット通知 <noreply@kinet-demo.kaitoy.xyz>"
    );
    assert_eq!(
        reqs[1].body["subject"],
        "[INC-42] 日本語の長い件名テスト：データベース接続エラーの調査について"
    );
    let text1 = reqs[1].body["text"].as_str().expect("text1");
    assert!(text1.contains("日本語の本文です。"));
    assert_eq!(
        reqs[1].body["headers"]["In-Reply-To"],
        "<ticket-42@kinet-demo.kaitoy.xyz>"
    );
    assert_eq!(
        reqs[1].body["headers"]["References"],
        "<root@kinet-demo.kaitoy.xyz> <ticket-42@kinet-demo.kaitoy.xyz>"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn lettre_maps_resend_errors_and_reuses_session_after_failure() {
    let (api_url, _captured) = start_mock_resend(vec![
        MockHttpReply {
            status: 422,
            body: r#"{"message":"Domain not verified"}"#.to_string(),
        },
        MockHttpReply {
            status: 429,
            body: r#"{"message":"Rate limit"}"#.to_string(),
        },
        MockHttpReply {
            status: 500,
            body: r#"{"message":"Internal"}"#.to_string(),
        },
        MockHttpReply {
            status: 200,
            body: r#"{"id":"ok"}"#.to_string(),
        },
    ])
    .await;

    let port = start_bridge(api_url, ServerConfig::default()).await;

    let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
        .port(port)
        .credentials(Credentials::new("resend".to_string(), "re_key".to_string()))
        .pool_config(PoolConfig::new())
        .build();

    let make_email = || {
        Message::builder()
            .from("noreply@example.com".parse().unwrap())
            .to("user@example.com".parse().unwrap())
            .subject("Test")
            .header(ContentType::TEXT_PLAIN)
            .body("Hi".to_string())
            .unwrap()
    };

    let err_422 = transport
        .send(make_email())
        .await
        .expect_err("422 should fail");
    assert!(err_422.is_permanent(), "422 must be permanent: {err_422:?}");

    let err_429 = transport
        .send(make_email())
        .await
        .expect_err("429 should fail");
    assert!(err_429.is_transient(), "429 must be transient: {err_429:?}");

    let err_500 = transport
        .send(make_email())
        .await
        .expect_err("500 should fail");
    assert!(err_500.is_transient(), "500 must be transient: {err_500:?}");

    transport
        .send(make_email())
        .await
        .expect("subsequent send on pooled transport should recover");
}

#[tokio::test(flavor = "current_thread")]
async fn rejects_unauthenticated_mail_and_oversized_data_and_oversized_line() {
    let (api_url, captured) = start_mock_resend(vec![]).await;
    let config = ServerConfig {
        max_message_bytes: 128,
        max_line_bytes: 64,
        ..ServerConfig::default()
    };
    let port = start_bridge(api_url, config).await;

    // 1. Reject MAIL FROM before AUTH, then authenticate via AUTH LOGIN, then reject oversized DATA.
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("220 "));

    reader
        .get_mut()
        .write_all(b"EHLO localhost\r\n")
        .await
        .unwrap();
    loop {
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        if line.starts_with("250 ") {
            break;
        }
    }

    reader
        .get_mut()
        .write_all(b"MAIL FROM:<a@example.com>\r\n")
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("530 "), "expected 530, got {line:?}");

    // AUTH LOGIN two-step
    reader.get_mut().write_all(b"AUTH LOGIN\r\n").await.unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("334 "));

    let user_b64 = format!("{}\r\n", BASE64_STANDARD.encode("resend"));
    reader
        .get_mut()
        .write_all(user_b64.as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("334 "));

    let pass_b64 = format!("{}\r\n", BASE64_STANDARD.encode("re_login_key"));
    reader
        .get_mut()
        .write_all(pass_b64.as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("235 "), "expected 235, got {line:?}");

    reader
        .get_mut()
        .write_all(b"MAIL FROM:<a@example.com>\r\n")
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("250 "));

    reader
        .get_mut()
        .write_all(b"RCPT TO:<b@example.com>\r\n")
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("250 "));

    reader.get_mut().write_all(b"DATA\r\n").await.unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("354 "));

    let oversized_body = format!(
        "Subject: big\r\n\r\n{}\r\n{}\r\n{}\r\n.\r\n",
        "a".repeat(50),
        "b".repeat(50),
        "c".repeat(50),
    );
    reader
        .get_mut()
        .write_all(oversized_body.as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("552 "), "expected 552, got {line:?}");

    reader.get_mut().write_all(b"QUIT\r\n").await.unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("221 "));

    // 2. Reject oversized command line (> max_line_bytes) cleanly.
    let stream2 = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect2");
    let mut reader2 = BufReader::new(stream2);
    line.clear();
    reader2.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("220 "));

    let long_cmd = format!("NOOP {}\r\n", "x".repeat(120));
    reader2
        .get_mut()
        .write_all(long_cmd.as_bytes())
        .await
        .unwrap();
    line.clear();
    reader2.read_line(&mut line).await.unwrap();
    assert!(
        line.starts_with("500 "),
        "expected 500 for oversized line, got {line:?}"
    );

    assert!(captured.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn healthcheck_succeeds_against_running_server() {
    let (api_url, _captured) = start_mock_resend(vec![]).await;
    let port = start_bridge(api_url, ServerConfig::default()).await;
    run_healthcheck(&format!("127.0.0.1:{port}"), Duration::from_secs(2))
        .await
        .expect("healthcheck should pass");
}

#[tokio::test(flavor = "current_thread")]
async fn handles_multibyte_utf8_in_mail_and_rcpt_without_panicking() {
    let (api_url, _captured) = start_mock_resend(vec![]).await;
    let port = start_bridge(api_url, ServerConfig::default()).await;

    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("220 "));

    let plain = BASE64_STANDARD.encode("\0resend\0re_key");
    reader
        .get_mut()
        .write_all(format!("AUTH PLAIN {plain}\r\n").as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("235 "));

    // Byte index 5 lands inside the second 3-byte UTF-8 character in "ああ".
    reader
        .get_mut()
        .write_all("MAIL ああ\r\n".as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("501 "), "expected 501, got {line:?}");

    reader
        .get_mut()
        .write_all(b"MAIL FROM:<a@example.com>\r\n")
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("250 "));

    // Byte index 3 lands inside the 3-byte UTF-8 character in "aあ".
    reader
        .get_mut()
        .write_all("RCPT aあ\r\n".as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("501 "), "expected 501, got {line:?}");

    reader.get_mut().write_all(b"QUIT\r\n").await.unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("221 "));
}

#[tokio::test(flavor = "current_thread")]
async fn closes_connection_after_oversized_auth_line() {
    let (api_url, _captured) = start_mock_resend(vec![]).await;
    let config = ServerConfig {
        max_line_bytes: 32,
        ..ServerConfig::default()
    };
    let port = start_bridge(api_url, config).await;

    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let mut reader = BufReader::new(stream);
    let mut line = String::new();

    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("220 "));

    reader.get_mut().write_all(b"AUTH LOGIN\r\n").await.unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("334 "));

    let oversized = format!("{}NOOP\r\n", "A".repeat(80));
    reader
        .get_mut()
        .write_all(oversized.as_bytes())
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("500 "), "expected 500, got {line:?}");

    // Server must close the connection immediately rather than parsing trailing bytes as commands.
    line.clear();
    let n = reader.read_line(&mut line).await.unwrap();
    assert_eq!(n, 0, "expected EOF after oversized AUTH line, got {line:?}");
}
