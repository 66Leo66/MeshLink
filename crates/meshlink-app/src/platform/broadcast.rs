//! WinIPBroadcast-style UDP broadcast forwarder for Windows LAN games.
//!
//! Many classic and co-op games (Minecraft, Terraria, Borderlands, etc.) send
//! room discovery packets to `255.255.255.255`, which Windows often routes only
//! out of the lowest-metric physical adapter instead of the virtual mesh TUN.
//! While enabled and connected, this helper mirrors selected LAN discovery
//! broadcasts onto the active virtual mesh subnet broadcast address.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Common LAN game discovery UDP ports mirrored across the mesh subnet.
pub const GAME_DISCOVERY_PORTS: &[u16] = &[
    1900,  // SSDP / UPnP discovery
    4445,  // Minecraft Java LAN
    7551,  // Minecraft Bedrock LAN / helper
    7777,  // Terraria / Unreal Engine LAN
    19132, // Minecraft Bedrock
    27015, // Source engine LAN
    27036, // Steam Remote Play / LAN
    37020, // Common co-op discovery
];

pub struct LanBroadcastForwarder {
    stop_flag: Arc<AtomicBool>,
    #[cfg(windows)]
    join: Option<std::thread::JoinHandle<()>>,
}

impl LanBroadcastForwarder {
    pub fn start(virtual_ip: Ipv4Addr) -> anyhow::Result<Self> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let join = {
            let flag = stop_flag.clone();
            let interfaces = if_addrs::get_if_addrs()?;
            let subnet_bcast = interfaces
                .iter()
                .find_map(|iface| match &iface.addr {
                    if_addrs::IfAddr::V4(addr) if addr.ip == virtual_ip => {
                        broadcast_for(virtual_ip, addr.prefixlen)
                    }
                    _ => None,
                })
                .ok_or_else(|| {
                    anyhow::anyhow!("Virtual adapter has no usable broadcast address")
                })?;
            let local: Vec<Ipv4Addr> = interfaces
                .iter()
                .filter(|iface| iface.is_oper_up() && !iface.is_p2p())
                .filter_map(|iface| match iface.ip() {
                    std::net::IpAddr::V4(ip)
                        if !ip.is_loopback() && !ip.is_unspecified() && ip != virtual_ip =>
                    {
                        Some(ip)
                    }
                    _ => None,
                })
                .collect();
            anyhow::ensure!(!local.is_empty(), "No active LAN interface");
            Some(
                std::thread::Builder::new()
                    .name("meshlink-bcast".to_string())
                    .spawn(move || {
                        run_forwarder_loop(virtual_ip, subnet_bcast, local, flag);
                    })?,
            )
        };
        #[cfg(not(windows))]
        let _ = virtual_ip;

        Ok(Self {
            stop_flag,
            #[cfg(windows)]
            join,
        })
    }

    pub fn stop(#[allow(unused_mut)] mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        #[cfg(windows)]
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LanBroadcastForwarder {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

#[cfg(any(windows, test))]
fn broadcast_for(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    if !(1..=30).contains(&prefix) {
        return None;
    }
    let broadcast = Ipv4Addr::from(u32::from(ip) | (u32::MAX >> prefix));
    (broadcast != ip && !broadcast.is_broadcast()).then_some(broadcast)
}

#[cfg(test)]
#[test]
fn broadcast_respects_the_mesh_prefix() {
    let ip = Ipv4Addr::new(10, 20, 1, 42);
    assert_eq!(broadcast_for(ip, 25), Some(Ipv4Addr::new(10, 20, 1, 127)));
    assert_eq!(broadcast_for(ip, 16), Some(Ipv4Addr::new(10, 20, 255, 255)));
    assert_eq!(broadcast_for(ip, 32), None);
    assert_eq!(broadcast_for(ip, 0), None);
}

#[cfg(windows)]
fn run_forwarder_loop(
    virtual_ip: Ipv4Addr,
    subnet_bcast: Ipv4Addr,
    local: Vec<Ipv4Addr>,
    stop: Arc<AtomicBool>,
) {
    use std::net::{SocketAddrV4, UdpSocket};
    use std::time::Duration;

    let Ok(sender) = UdpSocket::bind(SocketAddrV4::new(virtual_ip, 0)) else {
        log::warn!("LAN broadcast forwarder could not bind sender on {virtual_ip}");
        return;
    };
    if sender.set_broadcast(true).is_err() || sender.set_nonblocking(true).is_err() {
        return;
    }

    let mut listeners: Vec<(u16, UdpSocket)> = Vec::new();
    for &port in GAME_DISCOVERY_PORTS {
        if let Ok(sock) = bind_reuse_udp(port)
            && sock.set_nonblocking(true).is_ok()
        {
            listeners.push((port, sock));
        }
    }
    if listeners.is_empty() {
        log::debug!("LAN broadcast forwarder: no discovery ports available");
        return;
    }

    // 每轮最多检查 32 个数据包，每秒最多转发 32 个。
    let mut buf = [0u8; 4096];
    let mut sent = 0;
    let mut window = std::time::Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if window.elapsed() >= Duration::from_secs(1) {
            sent = 0;
            window = std::time::Instant::now();
        }
        for (port, sock) in &listeners {
            // 限定每轮处理量，断开时不能被持续到达的数据包拖住。
            for _ in 0..4 {
                let Ok((len, std::net::SocketAddr::V4(src))) = sock.recv_from(&mut buf) else {
                    break;
                };
                if len == 0 || sent >= 32 || !local.contains(src.ip()) {
                    continue;
                }
                let _ = sender.send_to(&buf[..len], SocketAddrV4::new(subnet_bcast, *port));
                sent += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(windows)]
fn bind_reuse_udp(port: u16) -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    use std::net::SocketAddrV4;

    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_broadcast(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())?;
    Ok(socket.into())
}
