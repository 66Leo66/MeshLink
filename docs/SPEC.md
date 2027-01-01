# MeshLink Engineering Specification (v1)

## 1. Overview & Goals

**MeshLink** is a lightweight, single-executable Windows desktop mesh networking client designed for gaming with friends. Non-technical users receive one `.exe` file, paste an invite link or hosted config URL, and click **Connect**.

Key design goals:
1. **Single-file Windows distribution**: Embeds the UI framework (CPUI v0.5.0, CPU-rendered, no WebView/GPU), both mesh engines (**EasyTier v2.7.2** and **VNT v2.0.13**, one active at a time), pure-Rust **riperf3 v0.8.0** (native Winsock, no `cygwin1.dll`), `wintun.dll`, application icon, and UAC manifest (`requireAdministrator`).
2. **Dead-simple UX for friends**: One-click Connect/Disconnect, one-click Copy Virtual IP, pasteable `meshlink://` invite links, hosted HTTPS configuration so the organizer can tune settings centrally.
3. **Full network visibility & control**: Live Nodes view (Peers & Servers), hop-by-hop forward route (`Direct P2P`, `Relayed via <peer>`, or `Server Relay`) and reverse route synced via peer RPC, plus client-side per-peer relay blacklisting enforced strictly in-process.
4. **Integrated end-to-end quality testing**: Embedded `riperf3` bandwidth/jitter/loss tests requiring explicit acceptance by the remote MeshLink peer (or manual standalone `iperf3 -s` target).
5. **Extensible architecture**: Trait-based `MeshEngine` abstraction and versioned `v1` config/invite/RPC schemas so future engines, telemetry fields, and platforms can be added cleanly.

---

## 2. Workspace Layout

- `docs/SPEC.md` — This specification.
- `patches/` — Minimal, version-pinned git patches applied to shallow clones in `.deps/` (gitignored):
  - `patches/easytier-v2.7.2-relay-blacklist.patch`
  - `patches/vnt-v2.0.13-relay-blacklist.patch`
- `scripts/setup-deps.sh` / `scripts/setup-deps.ps1` — Idempotent setup scripts to fetch pinned upstream tags (`EasyTier/EasyTier@v2.7.2`, `vnt-dev/vnt@v2.0.13`), apply patches, and download/verify official `wintun.dll` (`0.14.1`, `amd64`).
- `assets/meshlink.exe.manifest` — Windows manifest (`requireAdministrator`, `PerMonitorV2` DPI, CommonControls v6).
- `assets/meshlink.ico` — Multi-resolution application icon (16, 32, 48, 256).
- `crates/meshlink-core/` — Cross-platform core library (model, config, invite links, hosted config fetcher, relay blacklist, EasyTier & VNT engines, RPC v1, `riperf3` wrapper). All real integration tests run here.
- `crates/meshlink-app/` — Windows-scoped CPUI v0.5.0 desktop client (library surface for headless `cpui::Offscreen` tests + Windows `main.rs` entry with `SingleInstance`, `Tray`, `wintun` loader, and WinIPBroadcast-style LAN broadcast forwarder).
- `.github/workflows/release.yml` — `windows-latest` build & release workflow (no test CI mixed in).

**Upstream isolation**: `.deps/EasyTier` and `.deps/vnt` are NOT workspace members of the root `Cargo.toml`; they are consumed via relative path dependencies so each upstream crate resolves against its own workspace manifest.

**License**: LGPL-3.0 (compatible with EasyTier v2.7.2 LGPL-3.0, VNT v2.0.13 Apache-2.0, CPUI v0.5.0 Apache-2.0, and `riperf3` v0.8.0 MIT/Apache-2.0).

---

## 3. Unified Configuration Schema (`schema_version = 1`)

### 3.1 Hosted Configuration (`HostedConfig`)

Hosted at an HTTPS URL (e.g., GitHub Gist raw URL, static web server, or HTTP during local testing). Both **TOML** and **JSON** are supported (auto-detected via `Content-Type` header or body syntax).

```toml
schema_version = 1
profile_id = "friends-gaming-night"
name = "Friday Gaming Mesh"
description = "Low-latency mesh for Terraria / Minecraft / Borderlands"
revision = 3
updated_at = "2027-01-01T00:00:00Z"
engine = "easytier" # "easytier" | "vnt"
poll_interval_secs = 300 # optional, clamped to >= 30s
rpc_port = 27420 # optional, default 27420

[easytier]
network_name = "my-gaming-mesh"
network_secret = "change-me-shared-secret"
peers = ["tcp://relay.example.com:11010", "udp://relay.example.com:11010"]
dhcp = true
ipv4_cidr = "10.126.126.0/24" # optional hint
listeners = ["tcp://0.0.0.0:11010", "udp://0.0.0.0:11010"]
enable_kcp_proxy = false
enable_quic_proxy = false
enable_udp_fec = false
compress = true # zstd
disable_p2p = false
latency_first = false
enable_encryption = true
mtu = 1380

[vnt]
network_code = "my-gaming-mesh"
server_addrs = ["vnt.example.com:29872"]
password = "change-me-shared-secret"
cert_mode = "insecure" # "insecure" | "strict" (matches VNT cert modes)
udp_stun = []
tcp_stun = []
compress = true # LZ4
fec = false
mtu = 1380
```

### 3.2 Local Overrides (`LocalOverrides`) & Merge Semantics

Remote hosted config updates MUST NEVER overwrite a friend's local choices:
- `nickname: Option<String>` — Friendly display name shared over RPC.
- `disallowed_relays: BTreeSet<String>` — Peer identifiers blocked from acting as transit relays (EasyTier peer ID string or virtual IPv4; VNT virtual IPv4).
- `engine_override: Option<EngineKind>` — Optional local engine selection override.
- `static_ipv4: Option<String>` — Optional local static virtual IP override.
- `transport.easytier_compress`, `transport.vnt_compress`: `Option<bool>` — Override outgoing compression separately per engine. Unset follows the corresponding profile's `compress` value (defaults to `true` if absent; explicit `false` is preserved).
- `auto_connect: bool` — Optional local preference.

When a remote hosted config changes (detected via HTTP `ETag` `304 Not Modified` or body SHA-256 mismatch):
1. Validate `schema_version == 1` and active engine parameters.
2. Persist the updated remote snapshot atomically alongside the unchanged `LocalOverrides`.
3. Notify the UI and optionally trigger reconnect if network-affecting fields changed while connected (or flag "Update available" with one-click Apply/Reconnect).

Local manual profiles, including inline imports, are editable in place. Saving validates the draft before updating the saved snapshot. It preserves the local profile ID, other engine settings, and connection overrides. An active session keeps its original parameters until the user reconnects. Both inline invitations and the hosted JSON clipboard export use the saved profile ID and shared engine configuration, excluding local overrides and the inactive engine’s credentials. Exporting a file does not upload it or change the profile source. Import the hosted URL to start synchronization.

### 3.3 Persistence (`AppConfig`)

Stored atomically (write temp file + rename) as TOML:
- Windows: `%APPDATA%\MeshLink\config.toml`
- Other (tests/dev): `$XDG_CONFIG_HOME/meshlink/config.toml` or `~/.config/meshlink/config.toml`

Contains global preferences (default nickname, theme, minimize-to-tray, LAN broadcast forwarding, RPC port, speedtest history cap) and saved `MeshProfile` entries.

---

## 4. Invite Link Format (`meshlink://v1/...`)

Compact, single-line shareable code:

```
meshlink://v1/<base64url-nopad(JSON)>
```

Two payload variants (`#[serde(tag = "kind", rename_all = "snake_case")]`):
1. `hosted`: `{ "kind": "hosted", "url": "https://...", "name": "Optional Label", "sha256": "optional-hex" }`
2. `inline`: `{ "kind": "inline", "config": { ...HostedConfig... } }`

Parser accepts raw `meshlink://v1/...` links, whitespace-trimmed paste strings, and plain `https://...` / `http://...` URLs (auto-wrapped as `hosted` invite intent in the UI).

---

## 5. Mesh Engine Abstraction & Relay Blacklisting

### 5.1 `MeshEngine` Trait

```rust
#[async_trait]
pub trait MeshEngine: Send + Sync {
    fn engine_kind(&self) -> EngineKind;
    async fn start(&mut self, spec: EngineStartSpec) -> anyhow::Result<()>;
    async fn stop(&mut self) -> anyhow::Result<()>;
    async fn snapshot(&self) -> anyhow::Result<MeshSnapshot>;
    async fn set_disallowed_relays(&self, relays: BTreeSet<RelayKey>) -> anyhow::Result<()>;
    fn local_virtual_ip(&self) -> Option<Ipv4Addr>;
}
```

`EngineManager` owns at most one active `Box<dyn MeshEngine>` at any time, ensuring clean shutdown of the previous engine before starting another.

### 5.2 Strict Client-Side Relay Blacklist Semantics

**Core rule**: Disallowing peer `R` as a relay MUST prevent **transit traffic** from flowing through `R` to reach any third peer `C`, while **preserving direct communication** with `R` itself so `R` remains reachable in the mesh.

- **EasyTier v2.7.2 patch** (`patches/easytier-v2.7.2-relay-blacklist.patch`):
  - Adds `disallowed_relay_peers: Arc<RwLock<HashSet<PeerId>>>` (or `DashSet<PeerId>`) on `PeerRouteServiceImpl` / `OspfRouteTable`.
  - In `build_peer_graph_from_snapshot`: when expanding outgoing edges from `src_peer_id`, if `src_peer_id != my_peer_id` and `disallowed_relay_peers.contains(&src_peer_id)`, skip all outgoing edges from `src_peer_id`. Because incoming edges `X -> R` remain intact, `R` stays directly reachable (single hop `You -> R`), while no path `You -> R -> C` can be chosen!
  - Adds `get_route_path(dst_peer_id)` returning the reconstructed hop list (`Vec<PeerId>`) for both `LeastHop` and `LeastCost` policies.
  - Exposes `set_disallowed_relay_peers(peers: HashSet<PeerId>)` which updates the set and immediately invokes `update_route_table()`.
  - Also exposes read-only access to the `OspfRoute` / peer manager from `CoreInstance` / `PeerManager` as needed by `EasyTierEngine`.

- **VNT v2.0.13 patch** (`patches/vnt-v2.0.13-relay-blacklist.patch`):
  - Adds `disallowed_relay_peers: HashSet<Ipv4Addr>` to `RouteState` inside `RouteTableInner`.
  - In `RouteTableInner::get_by_id` (and relay selection paths): skip any route where `route.metric() > 1` (relayed) and its `route_key_owner` is present in `disallowed_relay_peers`. Direct routes (`metric == 1`) to a disallowed peer remain usable.
  - Exposes `set_disallowed_relay_peers(&self, peers: HashSet<Ipv4Addr>)`, `disallowed_relay_peers(&self) -> HashSet<Ipv4Addr>`, and `route_owner(&self, key: &RouteKey) -> Option<Ipv4Addr>` on `VntApi` and `RouteTable`, plus `NetworkManager::api()` if not already public.

---

## 6. MeshLink Peer RPC Protocol (`v1`)

After the mesh connects, each MeshLink instance binds a TCP listener on `<local_virtual_ip>:<rpc_port>` (default `27420`, configurable).

### 6.1 Framing & Authentication

Each frame:
- 4-byte big-endian unsigned length (`max = 1 MiB`)
- UTF-8 JSON `RpcEnvelope`:
  ```json
  {
    "version": 1,
    "msg_id": "uuid-or-monotonic-u64",
    "timestamp_ms": 1700000000000,
    "mac": "hex(HMAC-SHA256(key, version|msg_id|timestamp_ms|payload_json))",
    "payload": { ... }
  }
  ```
- `key = SHA256("meshlink-rpc-v1:" + active_network_secret)` (when secret is empty, HMAC uses a deterministic public-network domain key).
- Receivers reject frames with mismatched `version`, stale/skewed timestamps outside ±5 minutes (optional tolerance for friend clocks), or invalid HMAC (constant-time comparison).

### 6.2 Message Types (`RpcPayload`)

Tagged enum (`#[serde(tag = "type", rename_all = "snake_case")]`) for forward extensibility:
- `hello` — `{ nickname, app_version, engine, virtual_ip, nat_type }`
- `telemetry_request` — `{ requester_ip }`
- `telemetry_snapshot` — `{ nickname, app_version, engine, virtual_ip, nat_type, uptime_secs, tx_bytes, rx_bytes, route_to_requester: Option<RoutePath> }`
- `ping` — `{ seq, sent_at_us }`
- `pong` — `{ seq, sent_at_us, peer_rx_us }`
- `iperf3_request` — `{ test_id, requester_nickname, requester_ip, protocol: "tcp"|"udp", direction: "upload"|"download"|"bidir", duration_secs, parallel_streams, udp_bitrate_bps }`
- `iperf3_decision` — `{ test_id, accepted: bool, port: Option<u16>, reason: Option<String> }`
- `iperf3_complete` — `{ test_id, summary: Option<SpeedtestSummary>, error: Option<String> }`
- `error` — `{ code, message }`

Unknown future variants are surfaced cleanly as protocol version mismatches rather than panicking.

---

## 7. Quick checks and embedded `riperf3`

The short check is a separate optional RPC v1 extension. After a verified telemetry response, clients may request `quick_check_capabilities`; legacy clients need not understand it. Only advertise RPC actions for a fresh address and peer ID in the current session. The receiver checks the connected socket's source IP against its online mesh membership and applies its own policy on every `quick_check_request`. The default policy requires a non-empty network secret. An accepted check uses the same TCP connection, not the full iperf3 server. No client-defined target, rate, duration or stream count is accepted.

Eight echo requests measure round trips. Each direction independently steps through 4, 20 and 125 Mbps, advancing only at 65% or more of the previous target. Each step sends nine fixed blocks, counting the last eight for the rate. The total application payload for the data phases is at most 1,305,000 bytes each way. Only one inbound check may run at a time; a 20-second cooldown starts at acceptance, and the check has an 8-second deadline. Results are short-lived and do not enter full-test history.

Full tests retain the explicit approval flow:

1. Client user selects a MeshLink peer and parameters (TCP/UDP, Upload/Download/Bidir, duration 1–60s, parallel streams 1–8) and clicks **Start Test**.
2. Client sends `iperf3_request` over MeshLink RPC v1 to the target peer.
3. Target peer displays a modal approval dialog (**Accept** / **Decline**) with requester nickname, test parameters, and auto-decline countdown (30s).
4. On **Accept**, target binds an ephemeral one-shot `riperf3::ServerBuilder::new().bind_addr(mesh_ip).port(0)` listener, returns `iperf3_decision { accepted: true, port }`, and runs `bound.run_once().await` on a background task.
5. Client executes `riperf3::ClientBuilder::new(target_ip).port(port)` with matching options, streams progress samples to the live sparkline, and displays the final `SpeedtestSummary` (throughput Mbps, jitter ms, packet loss %, retransmits).
6. Users may also enter a manual `host:port` to test directly against any external standard `iperf3 -s` server (bypassing the MeshLink approval RPC).

---

## 8. Windows Packaging & Desktop Integration

- **UAC elevation**: `assets/meshlink.exe.manifest` requests `requireAdministrator` so virtual TUN creation and Windows Firewall/LAN broadcast forwarding work without manual "Run as administrator".
- **Embedded `wintun.dll`**: Included at compile time via `include_bytes!`, extracted atomically (SHA-256 checked) to `%LOCALAPPDATA%\MeshLink\bin\wintun.dll`, and loaded via `SetDllDirectoryW` before starting EasyTier or VNT.
- **Single instance & tray**: Uses `cpui-desktop` `SingleInstance::acquire("io.meshlink.client")` and `Tray` (Show, Connect/Disconnect, Quit). Closing the window minimizes to tray when enabled.
- **LAN broadcast forwarding**: Windows-only WinIPBroadcast-style helper that listens for UDP broadcasts (`255.255.255.255` / local subnet) and relays them across the active virtual mesh interface so LAN games discover rooms automatically.
- **GUI subsystem**: Release builds use `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`.
- **Single binary release**: `MeshLink-windows-x86_64.exe` built on `windows-latest` with `lto = "thin"`, `codegen-units = 1`, `opt-level = "s"` (or `"z"` tuned), `strip = "symbols"`, plus `SHA256SUMS.txt`.

---

## 9. UI Pages (CPUI v0.5.0)

Dark-first gaming utility aesthetic with crisp spacing, color-coded latency/route pills, and System/Dark/Light theme switcher:
1. **Home** — Status ring, one-click Connect/Disconnect CTA, active network & engine badge, one-click Copy Virtual IP, quick paste invite link / hosted URL bar, summary cards (Online Peers, Avg Latency, Hosted Config status).
2. **Nodes** — Tabbed Peers / Servers tables (search & filter), route badges (`Direct P2P`, `Relayed via <peer>`, `Server Relay`), latency, loss, TX/RX rates. Selecting a node opens the detail inspector with forward hop chain + reverse route (from RPC), **"Disallow this peer as relay"** switch, **Ping / Jitter Probe**, and **Run Speed Test**.
3. **Speed Test** — Target picker (MeshLink peer or manual `host:port`), protocol/direction/duration/streams controls, live CPUI `canvas` throughput chart, detailed result card, test history. Global modal dialog for incoming requests.
4. **Networks** — Saved profiles list, Add via Invite Link / Hosted URL / Manual EasyTier or VNT form, one-click Copy Invite Link, Hosted Config sync status + "Check Now" + local overrides overview.
5. **Settings** — Display nickname, theme selector, minimize to tray, LAN game broadcast forwarding toggle, RPC port, scrollable virtual log viewer (`ui.list`) with copy logs button.

---

## 10. Testing Strategy (Lightweight TDD, Real Instances)

No mocking of mesh engines, HTTP servers, RPC transport, or `riperf3`:
- `config_hosted_tests`: Real local TCP HTTP server serving TOML & JSON configs, ETag `304`, revision updates, invite link round-trips, local override preservation.
- `rpc_iperf3_tests`: Real TCP loopback RPC v1 sessions (HMAC rejection, telemetry & reverse route, ping/jitter, iperf3 decline, iperf3 accept + real `riperf3` TCP & UDP transfers).
- `easytier_real_mesh`: 3–4 real local `EasyTier` v2.7.2 instances (`no_tun = true`, loopback TCP) verifying peer discovery, relayed route reporting, and live rerouting when disallowing a transit relay peer while preserving direct connectivity.
- `vnt_real_mesh`: Real `vnt-core` `RouteTable` relay-owner lookup and client-side relay blacklisting verification + `VntEngine` lifecycle/config tests.
- `ui_smoke`: Headless `cpui::Offscreen` + `cpui::Context` rendering every MeshLink page, switching tabs, toggling relay rules, and opening dialogs without panicking.

GitHub Actions CI (`windows-latest`) focuses strictly on fast Windows release builds and tag-triggered releases (no test jobs mixed in).
