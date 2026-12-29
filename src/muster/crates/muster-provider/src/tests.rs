use super::*;
use reqwest::Client;

fn options() -> Options {
    Options {
        model: "example".into(),
        protocol: Protocol::Chat,
        helper: std::env::current_exe().unwrap(),
        endpoint: None,
        port: 0,
    }
}
fn key() -> String {
    "ab".repeat(32)
}

async fn fixture(bridge: Bridge) -> (String, Client) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}/muster-provider", listener.local_addr().unwrap());
    tokio::spawn(serve(listener, Arc::new(bridge)));
    (root, Client::builder().no_proxy().build().unwrap())
}

#[test]
fn fixed_destination_and_strong_key() {
    assert!(Bridge::new(options(), "").is_err());
    assert!(Bridge::new(options(), &"g".repeat(64)).is_err());
    for endpoint in [
        "http://api.example.org",
        "https://user@api.example.org",
        "https://api.example.org/path?key=example",
        "https://api.example.org/#fragment",
    ] {
        assert!(upstream::Remote::new(endpoint).is_err());
    }
    assert!(upstream::Remote::new("https://api.example.org/custom/path").is_ok());
}

#[tokio::test]
async fn rejects_wrong_key_origin_host_path_and_model_before_launch() {
    let (root, client) = fixture(Bridge::new(options(), &key()).unwrap()).await;
    let url = format!("{root}/v1/models");
    for (builder, expected) in [
        (client.get(&url).bearer_auth("invalid"), 401),
        (
            client
                .get(&url)
                .bearer_auth(key())
                .header("Origin", "https://example.org"),
            403,
        ),
        (
            client
                .get(&url)
                .bearer_auth(key())
                .header("Host", "example.org"),
            403,
        ),
        (
            client
                .get(url.replace("/muster-provider", ""))
                .bearer_auth(key()),
            404,
        ),
        (client.get(format!("{url}?q=x")).bearer_auth(key()), 403),
        (
            client
                .post(format!("{root}/v1/responses"))
                .bearer_auth(key()),
            404,
        ),
        (
            client
                .post(format!("{root}/v1/chat/completions"))
                .bearer_auth(key())
                .body(r#"{"model":"other"}"#),
            400,
        ),
    ] {
        assert_eq!(builder.send().await.unwrap().status(), expected);
    }
    let reply = client
        .get(url)
        .bearer_auth(key())
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&reply).unwrap()["data"][0]["id"],
        "example"
    );
}

#[cfg(unix)]
fn helper(script: &str) -> (tempfile::TempDir, Options) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private helper");
    std::fs::write(&path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    (
        dir,
        Options {
            helper: path,
            ..options()
        },
    )
}

#[cfg(unix)]
#[tokio::test]
async fn native_helpers_get_only_the_body_and_return_json_or_sse() {
    for protocol in [Protocol::Chat, Protocol::Messages, Protocol::Responses] {
        let (_dir, mut options) = helper(
            r#"
[ "$#" = 0 ]
input=$(cat)
echo 'diagnostic' >&2
case "$input" in
    *'"stream":true'*) printf 'data: {"text":"piece"}\n\ndata: [DONE]\n\n' ;;
    *) printf '%s' "$input" ;;
esac"#,
        );
        options.protocol = protocol;
        let (root, client) = fixture(Bridge::new(options, &key()).unwrap()).await;
        for stream in [false, true] {
            let payload = json!({"model":"example","stream":stream,"tools":[{"name":"fixture"}]});
            let res = client
                .post(format!("{root}{}", protocol.path()))
                .bearer_auth(key())
                .header("x-api-key", "not-forwarded")
                .body(payload.to_string())
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
            let data = res.text().await.unwrap();
            if stream {
                assert_eq!(data, "data: {\"text\":\"piece\"}\n\ndata: [DONE]\n\n")
            } else {
                assert_eq!(serde_json::from_str::<Value>(&data).unwrap(), payload)
            }
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn failing_helpers_do_not_leak_output_or_retry_auth() {
    for (script, remote, expected) in [
        ("cat >/dev/null; echo diagnostic; exit 2", false, 422),
        ("printf 'first\\nsecond\\n'", true, 401),
        ("echo credential; exit 2", true, 401),
    ] {
        let (_dir, mut options) = helper(script);
        if remote {
            options.endpoint = Some("https://example.invalid/unused".into())
        }
        let (root, client) = fixture(Bridge::new(options, &key()).unwrap()).await;
        let res = client
            .post(format!("{root}/v1/chat/completions"))
            .bearer_auth(key())
            .body(r#"{"model":"example"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), expected);
        assert_eq!(
            res.text().await.unwrap(),
            r#"{"error":{"message":"Provider request failed"}}"#
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn token_mode_refreshes_per_request_and_keeps_keys_separate() {
    use tokio_rustls::{TlsAcceptor, rustls};
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.cert.der().clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()).into(),
    )
    .unwrap();
    let tls = TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (_dir, mut options) = helper(
        r#"
if read -r line; then exit 1; fi
if [ -f "$0.used" ]; then echo second; else touch "$0.used"; echo first; fi"#,
    );
    options.endpoint = Some(format!("https://{}/fixed", listener.local_addr().unwrap()));
    options.protocol = Protocol::Messages;
    let mut bridge = Bridge::new(options, &key()).unwrap();
    let trust = reqwest::Certificate::from_der(cert.cert.der()).unwrap();
    bridge.remote.as_mut().unwrap().trust_fixture(trust);
    let task = tokio::spawn(async move {
        for token in ["first", "second"] {
            let (socket, _) = listener.accept().await.unwrap();
            let tls = tls.accept(socket).await.unwrap();
            http1::Builder::new()
                .keep_alive(false)
                .serve_connection(
                    TokioIo::new(tls),
                    service_fn(move |req: Request<Incoming>| async move {
                        assert_eq!(req.uri(), "/fixed");
                        assert_eq!(req.headers()["authorization"], format!("Bearer {token}"));
                        assert_eq!(req.headers()["anthropic-version"], "2023-06-01");
                        assert!(!req.headers().contains_key("x-api-key"));
                        let payload = req.into_body().collect().await.unwrap().to_bytes();
                        assert_eq!(payload, r#"{"model":"example"}"#);
                        Ok::<_, Infallible>(json_reply(json!({"type":"message"})))
                    }),
                )
                .await
                .unwrap();
        }
    });
    let (root, client) = fixture(bridge).await;
    for _ in 0..2 {
        let res = client
            .post(format!("{root}/v1/messages"))
            .bearer_auth(key())
            .header("x-api-key", "not-forwarded")
            .body(r#"{"model":"example"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        assert_eq!(res.text().await.unwrap(), r#"{"type":"message"}"#);
    }
    task.await.unwrap();
}
