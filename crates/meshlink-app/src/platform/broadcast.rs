//! WinIPBroadcast-style UDP broadcast forwarder for Windows LAN games.
//!
//! Many classic and co-op games (Minecraft, Terraria, Borderlands, etc.) send
//! room discovery packets to `255.255.255.255`, which Windows often routes only
//! out of the lowest-metric physical adapter instead of the virtual mesh TUN.
//! While enabled and connected, this helper mirrors selected LAN discovery
//! broadcasts onto the active virtual mesh subnet broadcast address.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
            let octets = virtual_ip.octets();
            let subnet_bcast = Ipv4Addr::new(octets[0], octets[1], octets[2], 255);
            Some(std::thread::Builder::new()
                .name("meshlink-bcast".to_string())
                .spawn(move || {
                    run_forwarder_loop(virtual_ip, subnet_bcast, flag);
                })?)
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

#[cfg(windows)]
fn run_forwarder_loop(virtual_ip: Ipv4Addr, subnet_bcast: Ipv4Addr, stop: Arc<AtomicBool>) {
    use std::net::{SocketAddrV4, UdpSocket};
    use std::time::Duration;

    // Bind one non-blocking relay sender on the virtual interface IP.
    let Ok(sender) = UdpSocket::bind(SocketAddrV4::new(virtual_ip, 0)) else {
        log::warn!("LAN broadcast forwarder could not bind sender on {virtual_ip}");
        return;
    };
    let _ = sender.set_broadcast(true);

    let mut listeners: Vec<(u16, UdpSocket)> = Vec::new();
    for &port in GAME_DISCOVERY_PORTS {
        if let Ok(sock) = bind_reuse_udp(port) {
            let _ = sock.set_nonblocking(true);
            listeners.push((port, sock));
        }
    }
    if listeners.is_empty() {
        log::debug!("LAN broadcast forwarder: no discovery ports available");
        return;
    }

    let mut buf = [0u8; 4096];
    while !stop.load(Ordering::Relaxed) {
        let mut forwarded_any = false;
        for (port, sock) in &listeners {
            while let Ok((len, src)) = sock.recv_from(&mut buf) {
                // Skip packets that already originated from our own virtual IP to avoid loops.
                if let std::net::SocketAddr::V4(v4) = src
                    && *v4.ip() == virtual_ip
                {
                    continue;
                }
                let _ = sender.send_to(&buf[..len], SocketAddrV4::new(subnet_bcast, *port));
                forwarded_any = true;
            }
        }
        if !forwarded_any {
            std::thread::sleep(Duration::from_millis(25));
        }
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
