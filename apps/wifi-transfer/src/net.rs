//! The Wi-Fi: up or not, and the address the browser opens.

use std::fs;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;
use std::process::Command;

const WLAN: &str = "/sys/class/net/wlan0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Wi-Fi off, or not connected to a network.
    Offline,
    Online(Ipv4Addr),
}

/// `wlan0`'s IPv4 address, from `ip -4 -o addr show wlan0`
/// (`27: wlan0    inet 192.168.1.25/24 brd …`).
fn wlan_address() -> Option<Ipv4Addr> {
    let out = Command::new("ip").args(["-4", "-o", "addr", "show", "wlan0"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut words = text.split_whitespace();
    words.find(|w| *w == "inet")?;
    words.next()?.split('/').next()?.parse().ok()
}

/// The address of the interface that leads to the outside: connecting a UDP socket sends
/// nothing, it only picks the route. For the PC (the emulator), which has no `wlan0`.
fn routed_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

pub fn network() -> Network {
    let address = if Path::new(WLAN).exists() {
        let up = fs::read_to_string(Path::new(WLAN).join("operstate")).is_ok_and(|s| s.trim() == "up");
        if up { wlan_address() } else { None }
    } else {
        routed_address()
    };
    address.map_or(Network::Offline, Network::Online)
}
