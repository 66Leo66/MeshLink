use meshlink_core::{
    AppConfig, ConfigStorage, EasyTierProfileConfig, EngineKind, HostedConfig, HostedConfigFetcher,
    HostedFetchOutcome, InviteLink, MeshProfile, RelayBlacklist,
};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct SharedServerState {
    body: String,
    content_type: &'static str,
    etag: String,
}

async fn spawn_http_server(
    state: Arc<Mutex<SharedServerState>>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let state = state.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let if_none_match = req.lines().find_map(|line| {
                    let lower = line.to_ascii_lowercase();
                    if lower.starts_with("if-none-match:") {
                        Some(line.split_once(':')?.1.trim().to_string())
                    } else {
                        None
                    }
                });

                let (body, content_type, etag) = {
                    let s = state.lock().unwrap();
                    (s.body.clone(), s.content_type, s.etag.clone())
                };

                let response = if if_none_match.as_deref() == Some(etag.as_str()) {
                    format!(
                        "HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/meshlink.toml"), handle)
}

#[tokio::test]
async fn hosted_config_fetch_etag_304_and_revision_update_toml_and_json() {
    let toml_v1 = r#"
schema_version = 1
profile_id = "friends-night"
name = "Friday Gaming"
description = "Terraria & Minecraft"
revision = 1
engine = "easytier"
poll_interval_secs = 120
rpc_port = 27420

[easytier]
network_name = "friday-mesh"
network_secret = "super-secret"
peers = ["tcp://127.0.0.1:11010"]
dhcp = true
"#;
    let state = Arc::new(Mutex::new(SharedServerState {
        body: toml_v1.to_string(),
        content_type: "application/toml; charset=utf-8",
        etag: "\"rev-1\"".to_string(),
    }));
    let (url, server) = spawn_http_server(state.clone()).await;

    let fetcher = HostedConfigFetcher::new().unwrap();

    // 1. Initial TOML fetch
    let outcome = fetcher.fetch(&url, None, None).await.unwrap();
    let (cfg1, etag1, sha1, synced1) = match outcome {
        HostedFetchOutcome::Updated {
            config,
            etag,
            sha256,
            fetched_at,
        } => (config, etag, sha256, fetched_at),
        other => panic!("expected Updated, got {other:?}"),
    };
    assert_eq!(cfg1.revision, 1);
    assert_eq!(cfg1.engine, EngineKind::EasyTier);
    assert_eq!(cfg1.name, "Friday Gaming");
    assert_eq!(etag1.as_deref(), Some("\"rev-1\""));

    let mut profile =
        MeshProfile::new_hosted(url.clone(), cfg1, etag1.clone(), sha1.clone(), synced1);
    profile.overrides.nickname = Some("Leo".to_string());
    profile
        .overrides
        .disallowed_relays
        .insert("424242".to_string());

    // 2. Unchanged ETag returns 304 NotModified
    let not_mod = fetcher
        .fetch(&url, etag1.as_deref(), Some(&sha1))
        .await
        .unwrap();
    assert!(matches!(not_mod, HostedFetchOutcome::NotModified { .. }));

    // 3. Same body with new ETag still returns NotModified via SHA-256 check
    {
        let mut s = state.lock().unwrap();
        s.etag = "\"rev-1-mirror\"".to_string();
    }
    let not_mod_sha = fetcher
        .fetch(&url, etag1.as_deref(), Some(&sha1))
        .await
        .unwrap();
    assert!(matches!(
        not_mod_sha,
        HostedFetchOutcome::NotModified { .. }
    ));

    // 4. Server switches to revision 2 in JSON format using VNT engine
    let json_v2 = serde_json::json!({
        "schema_version": 1,
        "profile_id": "friends-night",
        "name": "Friday Gaming (VNT)",
        "revision": 2,
        "engine": "vnt",
        "rpc_port": 27420,
        "vnt": {
            "network_code": "friday-vnt",
            "server_addrs": ["127.0.0.1:29872"],
            "password": "vnt-secret"
        }
    })
    .to_string();
    {
        let mut s = state.lock().unwrap();
        s.body = json_v2;
        s.content_type = "application/json";
        s.etag = "\"rev-2\"".to_string();
    }

    let updated = fetcher
        .fetch(&url, etag1.as_deref(), Some(&sha1))
        .await
        .unwrap();
    match updated {
        HostedFetchOutcome::Updated {
            config,
            etag,
            sha256,
            fetched_at,
        } => {
            assert_eq!(config.revision, 2);
            assert_eq!(config.engine, EngineKind::Vnt);
            let changed = profile.apply_remote_update(config, etag, sha256, fetched_at);
            assert!(changed);
        }
        other => panic!("expected Updated, got {other:?}"),
    }

    // Local overrides MUST survive remote hosted config updates.
    assert_eq!(profile.overrides.nickname.as_deref(), Some("Leo"));
    assert!(profile.overrides.disallowed_relays.contains("424242"));
    assert_eq!(profile.effective_engine(), EngineKind::Vnt);

    server.abort();
}

#[test]
fn invite_link_roundtrip_hosted_inline_and_plain_url() {
    let hosted = InviteLink::hosted(
        "https://example.com/mesh.toml",
        Some("Squad LAN".to_string()),
        Some("deadbeef".to_string()),
    );
    let encoded = hosted.encode().unwrap();
    assert!(encoded.starts_with("meshlink://v1/"));
    assert_eq!(InviteLink::parse(&encoded).unwrap(), hosted);

    let plain = InviteLink::parse("  https://example.com/cfg.json  ").unwrap();
    assert!(
        matches!(plain, InviteLink::Hosted { url, .. } if url == "https://example.com/cfg.json")
    );

    let mut cfg = HostedConfig::default();
    cfg.name = "LAN Night".to_string();
    cfg.easytier = Some(EasyTierProfileConfig {
        network_name: "lan-night".to_string(),
        network_secret: "pw123".to_string(),
        peers: vec!["tcp://relay.example.com:11010".to_string()],
        ..Default::default()
    });
    let inline = InviteLink::inline(cfg);
    let encoded_inline = inline.encode().unwrap();
    assert_eq!(InviteLink::parse(&encoded_inline).unwrap(), inline);

    assert!(InviteLink::parse("ftp://not-allowed.example.com/a").is_err());
    assert!(InviteLink::parse("meshlink://v1/!!!not-base64!!!").is_err());
}

#[test]
fn compression_defaults_on_for_both_engines_and_respects_explicit_opt_out() {
    let legacy = HostedConfig::parse_auto(
        r#"
name = "Friends"
[easytier]
network_name = "friends"
[vnt]
network_code = "friends"
server_addrs = ["127.0.0.1:29872"]
"#,
        None,
    )
    .unwrap();
    for cfg in [HostedConfig::default(), legacy] {
        assert!(cfg.easytier.unwrap().compress);
        assert!(cfg.vnt.unwrap().compress);
    }

    let disabled = HostedConfig::parse_auto(
        r#"{
            "name": "Friends",
            "easytier": {"network_name": "friends", "compress": false},
            "vnt": {"network_code": "friends", "compress": false}
        }"#,
        None,
    )
    .unwrap();
    let profile = MeshProfile::new_manual(disabled);
    assert!(!profile.effective_easytier().unwrap().compress);
    assert!(!profile.effective_vnt().unwrap().compress);
}

#[test]
fn local_transport_overrides_survive_remote_updates_and_can_be_cleared() {
    use meshlink_core::{TcpProxy, VntProfileConfig};
    let mut cfg = HostedConfig::default();
    cfg.vnt = Some(VntProfileConfig::default());
    let mut p = MeshProfile::new_manual(cfg.clone());
    let initial = p.effective_easytier().unwrap();
    assert!(!initial.latency_first && !initial.enable_fec);
    p.overrides.transport.latency_first = Some(true);
    p.overrides.transport.easytier_fec = Some(true);
    p.overrides.transport.easytier_compress = Some(false);
    p.overrides.transport.tcp_proxy = Some(TcpProxy::Quic);
    p.overrides.transport.vnt_fec = Some(true);
    p.overrides.transport.vnt_compress = Some(true);
    cfg.easytier.as_mut().unwrap().enable_kcp_proxy = true;
    cfg.vnt.as_mut().unwrap().compress = false;
    p.apply_remote_update(cfg.clone(), None, "updated".into(), "now".into());
    let saved: MeshProfile = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
    let et = saved.effective_easytier().unwrap();
    assert!(et.enable_fec && et.latency_first && et.enable_quic_proxy && !et.enable_kcp_proxy);
    assert!(!et.compress);
    let vnt = saved.effective_vnt().unwrap();
    assert!(vnt.fec && vnt.compress);
    assert_eq!(saved.remote, cfg);
    p.overrides.transport = Default::default();
    assert_eq!(p.effective_easytier(), cfg.easytier);
    assert_eq!(p.effective_vnt(), cfg.vnt);
}

#[test]
fn atomic_config_storage_preserves_profiles_and_overrides() {
    let tmp_dir = std::env::temp_dir().join(format!("meshlink-cfg-test-{}", uuid::Uuid::new_v4()));
    let path = tmp_dir.join("config.toml");
    let storage = ConfigStorage::new(&path);

    let mut app_cfg = AppConfig::default();
    let mut profile = MeshProfile::new_manual(HostedConfig::default());
    profile.overrides.nickname = Some("Alice".to_string());
    profile.overrides.disallowed_relays =
        BTreeSet::from(["1001".to_string(), "10.0.0.9".to_string()]);
    let id = app_cfg.upsert_profile(profile);
    storage.save(&app_cfg).unwrap();

    let loaded = storage.load().unwrap();
    assert_eq!(loaded.active_profile_id.as_deref(), Some(id.as_str()));
    let p = loaded.active_profile().unwrap();
    assert_eq!(p.overrides.nickname.as_deref(), Some("Alice"));
    assert!(p.overrides.disallowed_relays.contains("1001"));
    assert!(p.overrides.disallowed_relays.contains("10.0.0.9"));

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn relay_blacklist_parses_easytier_ids_and_ipv4() {
    let bl = RelayBlacklist::new();
    assert!(bl.set_disallowed("123456", true));
    assert!(!bl.set_disallowed("123456", true));
    assert!(bl.set_disallowed("10.26.0.5", true));
    assert!(bl.contains("123456"));
    assert_eq!(bl.as_easytier_peer_ids(), BTreeSet::from([123456u32]));
    assert_eq!(
        bl.as_ipv4_addrs(),
        BTreeSet::from(["10.26.0.5".parse().unwrap()])
    );
    assert!(!bl.toggle("123456"));
    assert!(!bl.contains("123456"));
}
