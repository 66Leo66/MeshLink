# MeshLink

A lightweight, single-file **Windows** mesh networking client for gaming with friends, built in Rust with [CPUI](https://cpui.io) (`0.5.0`).

Share one `meshlink://v1/...` invite link or hosted config URL — friends download `MeshLink-windows-x86_64.exe`, paste it, and click **Connect**. No installer, no driver hunting, no manual config editing.

## Features

- **Dual mesh engines (one active at a time)**
  - **EasyTier `v2.7.2`** (embedded in-process)
  - **VNT `v2.0.13`** (embedded in-process)
  - Targeted LGPL-3.0 patches in [`patches/`](patches/) add **strict client-side per-peer relay blacklisting** and full multi-hop path reporting without disconnecting direct access to blacklisted peers.
- **Hosted configuration & invite links**
  - Pull TOML or JSON config from any HTTPS URL (GitHub Gist, raw file, web server) with `ETag` (`304 Not Modified`) and SHA-256 change detection plus background polling.
  - Compact `meshlink://v1/...` invite links (hosted URL or inline profile).
  - Local overrides (nickname, blocked relay peers, static IP, engine override) are never clobbered when remote config updates arrive.
- **Nodes, route tracing & relay blacklisting**
  - Dedicated **Peers** and **Servers** tabs with latency, jitter, packet loss, NAT type, traffic totals, and MeshLink version.
  - View forward path (`You → Relay → Peer`) and peer-reported reverse path (`Peer → ... → You`).
  - One-click **Disallow as relay** toggle to keep bad peers out of your relay graph while staying directly reachable to them.
- **Quick peer checks**
  - Open an online MeshLink peer and click **Quick check**. Eight short round trips and two adaptive TCP transfers run over the authenticated RPC connection, without opening another port or prompting the receiver. This is a MeshLink-specific check, not a full iperf3 run.
  - The receiver enables checks on shared-secret networks by default. Change **Settings → Advanced Network → Allow quick checks** to disable them or explicitly allow open networks. Maximum test payload: 2.61 MB total (excluding framing, tunnel overhead and retransmissions). One check per receiver every 20 seconds, with an 8-second deadline.
  - Each direction starts small and stops early on slow paths. The highest target rate is 125 Mbps. Measurements estimate capacity, not guaranteed line speed. Old clients retain supported actions; native EasyTier/VNT peers do not get RPC controls.
- **Full `iperf3` quality testing**
  - Pure-Rust, wire-compatible **`riperf3 v0.8.0`** embedded in-process (native Winsock, no `cygwin1.dll`).
  - End-to-end tests require explicit **Accept / Decline** approval from the remote friend via **MeshLink RPC v1** before launching an ephemeral one-shot server.
  - The embedded full test uses highly compressible data and reports throughput before compression. To estimate link bandwidth, turn off **Send compression** on both PCs and reconnect before testing. **Quick check** uses randomized data.
  - Also supports manual standalone `iperf3 -s` targets (`host:port`).
- **Windows gaming polish**
  - Single executable with embedded official **`wintun.dll` (amd64, v0.14.1)**, application icon, and `requireAdministrator` manifest.
  - System tray, minimize-to-tray, and single-instance window focus.
  - Built-in WinIPBroadcast-style UDP LAN game broadcast forwarder (Minecraft, Terraria, Source engine, Steam LAN, SSDP, etc.).
- **MeshLink RPC v1**
  - HMAC-SHA256 authenticated framed JSON over TCP (default port `27420`), keyed by the active network secret: `Hello`, `TelemetryRequest`/`TelemetrySnapshot`, `Ping`/`Pong`, and `Iperf3Request`/`Iperf3Decision`/`Iperf3Complete`.

## Quick Start (Friends)

1. Download **`MeshLink-windows-x86_64.exe`** from the latest GitHub Release or Actions artifact.
2. Run it (accept the Windows Administrator prompt required for virtual network adapters).
3. On **Home**, paste the `meshlink://v1/...` invite link or hosted config URL from your host.
4. Click **Connect**. MeshLink saves the network so you can reconnect without the invite. To save a network without switching, use **Networks → Import** instead.

Once connected, copy your virtual IP or open a peer to inspect both routes. If a hosted update needs a reconnect, your current game connection stays in place until you choose to reconnect.

## Editing and hosting a network

- **Networks → Manage → Edit network** edits a local network in place, including a network imported from an inline invitation. The saved network keeps its ID, connection tuning, and relay preferences. Reconnect to use the new settings. Old inline invitations do not update; copy a new invitation after editing.
- **Networks → Manage → Copy hosted config** copies the saved network’s JSON, including its shared secret, but not this PC’s overrides or the other engine’s credentials. Nothing is uploaded. Save it as `meshlink.json` and serve it at a stable HTTPS URL that returns the file directly without an interactive login. Keep the file and link private. Hosting the file does not run a relay or VNT server.
- Import the URL on every PC, including the organizer’s, via **Networks → Import**. Disconnect first if replacing the currently connected network. Using the same `profile_id` updates the existing entry and keeps its local overrides.
- Edit the hosted file at the same URL and increment `revision` to distribute changes. Connected clients check every five minutes by default. Use **Check Hosted Updates** on the active network to check sooner. Hosted networks follow the file; use **Connection tuning** for local overrides.

## Hosted Configuration Example (TOML)

Host a TOML (or JSON) file over HTTPS and update `revision` whenever you tune servers or engine parameters:

```toml
schema_version = 1
profile_id = "weekend-gaming"
name = "Weekend Gaming Mesh"
description = "Low-latency gaming mesh for friends"
revision = 1
engine = "easytier"          # "easytier" or "vnt"
poll_interval_secs = 300     # minimum effective interval is 30s
rpc_port = 27420

[easytier]
network_name = "my-gaming-group"
network_secret = "change-this-shared-secret"
peers = ["tcp://relay.example.com:11010"]
dhcp = true
ipv4_cidr = "10.126.126.0/24"
listeners = ["tcp://0.0.0.0:11010", "udp://0.0.0.0:11010"]
enable_kcp_proxy = false
enable_quic_proxy = false
enable_udp_fec = false
compress = true             # zstd
disable_p2p = false
latency_first = false
enable_encryption = true
mtu = 1380

[vnt]
network_code = "my-gaming-group"
server_addrs = ["vnt2.rustvnt.com:29872"]
password = "change-this-shared-secret"
cert_mode = "insecure"       # "insecure" or "strict"
compress = true             # LZ4
fec = false
mtu = 1380
```

Because both `[easytier]` and `[vnt]` can live in the same hosted config, you can switch the group between engines by changing `engine` and bumping `revision`. Friends' local overrides (nickname, blocked relay peers, static IP) stay intact across syncs.

## Connection tuning

**Networks → Manage → Connection tuning** overrides this PC only. Reconnect to apply changes. Choose **Inherit** to follow the invite or hosted configuration again. Sending an invite never sends these local overrides.

- New EasyTier profiles prefer fewer hops and use latency as a tie-breaker. `latency_first` may choose a longer path for lower total latency, not lower jitter or loss. Try it if the direct route is consistently slower than a stable relay. Existing explicit choices are preserved.
- `compress` defaults to `true` for both engines (EasyTier: zstd; VNT: LZ4). Existing `false` values are preserved. The setting controls outgoing data only; this build can still decode compressed packets when it is off. If a peer lacks the decoder (for example, an older MeshLink build without zstd), turn off sending compression on that network before connecting. Neither engine negotiates data compression automatically.
- EasyTier `enable_udp_fec` requests error correction on compatible direct UDP links. VNT `fec` adds outbound redundancy. Both cost bandwidth and can increase delay; they are off by default.
- EasyTier KCP and QUIC proxies are alternatives for TCP on lossy paths, not accelerators for a game's native UDP. Both are off by default.

## Architecture

- [`docs/SPEC.md`](docs/SPEC.md) — full technical specification.
- [`crates/meshlink-core/`](crates/meshlink-core/) — config schema, invite links, hosted fetcher, atomic storage, relay blacklist policy, MeshLink RPC v1, `riperf3` runner, and EasyTier/VNT adapters.
- [`crates/meshlink-app/`](crates/meshlink-app/) — CPUI `0.5.0` desktop UI, async controller, Windows platform layer (`wintun.dll` loader, LAN broadcast forwarder), and `winresource` build script.
- [`patches/`](patches/) — minimal upstream patches for EasyTier `v2.7.2` and VNT `v2.0.13`.
- [`scripts/`](scripts/) — reproducible dependency fetch, patch, and `wintun.dll` SHA-256 verification scripts.

## Local Development & Real-Instance Testing

Prerequisites: Rust stable toolchain and `protoc` (`protobuf-compiler`, required by `easytier-proto`).

```powershell
# Windows (PowerShell)
./scripts/setup-deps.ps1
cargo build --release -p meshlink-app --bin meshlink
```

```bash
# Linux (for core engine/RPC/riperf3 tests and headless CPUI Offscreen UI smoke tests)
./scripts/setup-deps.sh --skip-wintun
cargo test --workspace
```

The test suite uses real local instances (no mocked engines, HTTP servers, RPC, or `riperf3`):
- `config_hosted_tests`: real local TCP HTTP server (TOML/JSON, ETag `304`, SHA-256, override preservation, invite links, atomic storage).
- `rpc_iperf3_tests`: real TCP HMAC-SHA256 RPC + embedded `riperf3` TCP/UDP transfers.
- `easytier_real_mesh`: 4 real local EasyTier `v2.7.2` instances verifying multi-hop path reporting and live relay-blacklist rerouting.
- `vnt_real_mesh`: real VNT `v2.0.13` config builder and `RouteTable` relay-blacklist verification.
- `ui_smoke`: headless `cpui::Offscreen` render pass covering all 5 pages, node inspector, and incoming `iperf3` dialog.

## Releases & CI

[`.github/workflows/release.yml`](.github/workflows/release.yml) builds the Windows `x86_64` single-file release executable on `windows-latest`, uploads `MeshLink-windows-x86_64.exe` and `SHA256SUMS.txt` as workflow artifacts, and publishes a GitHub Release on `v*` tags.

## License

Licensed under **LGPL-3.0-or-later** ([`LICENSE`](LICENSE)). Upstream modifications to EasyTier and VNT are maintained as clean patch files under [`patches/`](patches/).
