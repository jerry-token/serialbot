// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! This computer's IPv4 addresses: which one other devices on the network
//! can reach it at, for the TCP server, UDP and the MCP server.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// One IPv4 address of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalAddress {
    /// The network adapter's name (`eth0`, `wlan0`, `Wi-Fi`, `Ethernet`…).
    pub interface: String,
    /// Its address.
    pub ip: Ipv4Addr,
    /// The adapter the default route uses: the address most other devices
    /// can reach.
    pub default_route: bool,
    /// The adapter looks like a virtual one (Docker, a VM, a VPN, WSL…),
    /// which devices on the local network usually cannot reach.
    pub virtual_adapter: bool,
}

/// This computer's IPv4 address on the network its default route uses, or
/// `None` without one. Asks the OS which local address a UDP "connection"
/// would use; no packet is sent.
pub fn default_route_ip() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    // A documentation address (TEST-NET-1): only the route is looked up.
    socket.connect(("192.0.2.1", 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// This computer's IPv4 addresses other than loopback, best first (see
/// [`order_addresses`]). Empty when the OS does not list any.
pub fn local_addresses() -> Vec<LocalAddress> {
    let found = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) => Some((i.name, ip)),
            IpAddr::V6(_) => None,
        })
        .collect();
    order_addresses(found, default_route_ip())
}

/// Names (or parts of names, case ignored) of adapters that are usually
/// virtual.
const VIRTUAL_NAMES: &[&str] = &[
    "docker",
    "br-",
    "veth",
    "virbr",
    "vmnet",
    "vboxnet",
    "virtualbox",
    "vmware",
    "vethernet",
    "hyper-v",
    "wsl",
    "podman",
    "cni",
    "flannel",
    "lxc",
    "lxd",
    "tailscale",
    "zerotier",
    "wireguard",
    "utun",
    "tun",
    "tap",
    "wg",
    "zt",
];

/// Whether an adapter named `name` looks virtual.
fn looks_virtual(name: &str) -> bool {
    let name = name.to_lowercase();
    VIRTUAL_NAMES.iter().any(|v| {
        // Short names only count at the start ("tun0", not "Ethernet-tuned").
        if v.len() <= 3 {
            name.starts_with(v)
        } else {
            name.contains(v)
        }
    })
}

/// Turns `(adapter, address)` pairs into [`LocalAddress`]es, best first:
/// the default route's address, then real adapters, then link-local
/// (169.254.x.x) ones, then virtual adapters, by name within each group.
/// Loopback, unspecified and repeated addresses are left out.
pub fn order_addresses(
    found: Vec<(String, Ipv4Addr)>,
    default: Option<Ipv4Addr>,
) -> Vec<LocalAddress> {
    let mut list: Vec<LocalAddress> = Vec::new();
    for (interface, ip) in found {
        if ip.is_loopback() || ip.is_unspecified() || list.iter().any(|a| a.ip == ip) {
            continue;
        }
        list.push(LocalAddress {
            virtual_adapter: looks_virtual(&interface),
            default_route: Some(ip) == default,
            interface,
            ip,
        });
    }
    list.sort_by_key(|a| {
        (
            !a.default_route,
            a.virtual_adapter,
            a.ip.is_link_local(),
            a.interface.to_lowercase(),
            a.ip,
        )
    });
    list
}

/// How many addresses a note lists at most.
const NOTE_ADDRESSES: usize = 4;

/// A note for the log saying where a socket bound to `bound` can be
/// reached, e.g. `listening on port 9000; other devices can connect to
/// 192.168.1.23:9000 (eth0)`. `verb` starts it ("listening", "receiving");
/// `addresses` are this computer's, best first.
pub fn reachable_note(verb: &str, bound: SocketAddr, addresses: &[LocalAddress]) -> String {
    let port = bound.port();
    match bound.ip() {
        ip if ip.is_loopback() => format!("{verb} on {bound}, for this computer only"),
        ip if !ip.is_unspecified() => format!("{verb} on {bound}"),
        _ => {
            // Virtual adapters only when there is nothing else.
            let real: Vec<&LocalAddress> =
                addresses.iter().filter(|a| !a.virtual_adapter).collect();
            let shown: Vec<&LocalAddress> = if real.is_empty() {
                addresses.iter().collect()
            } else {
                real
            };
            if shown.is_empty() {
                return format!("{verb} on port {port}; this computer has no network address yet");
            }
            let list: Vec<String> = shown
                .iter()
                .take(NOTE_ADDRESSES)
                .map(|a| format!("{}:{port} ({})", a.ip, a.interface))
                .collect();
            let more = shown.len().saturating_sub(NOTE_ADDRESSES);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            format!(
                "{verb} on port {port}; other devices can reach it at {}{more}",
                list.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(name: &str, ip: [u8; 4]) -> (String, Ipv4Addr) {
        (name.to_string(), Ipv4Addr::from(ip))
    }

    #[test]
    fn addresses_are_ordered_best_first() {
        let list = order_addresses(
            vec![
                a("docker0", [172, 17, 0, 1]),
                a("wlan0", [10, 0, 0, 5]),
                a("lo", [127, 0, 0, 1]),
                a("eth1", [169, 254, 3, 4]),
                a("eth0", [192, 168, 1, 23]),
                a("vEthernet (WSL)", [172, 20, 0, 1]),
                a("enp3s0", [192, 168, 1, 23]),
                a("any", [0, 0, 0, 0]),
                a("Ethernet", [192, 168, 2, 2]),
            ],
            Some(Ipv4Addr::new(10, 0, 0, 5)),
        );
        let names: Vec<&str> = list.iter().map(|a| a.interface.as_str()).collect();
        assert_eq!(
            names,
            [
                "wlan0",
                "eth0",
                "Ethernet",
                "eth1",
                "docker0",
                "vEthernet (WSL)"
            ],
            "default route, real by name, link-local, then virtual; loopback, 0.0.0.0 and \
             repeats left out"
        );
        assert!(list[0].default_route && !list[1].default_route);
        assert!(list[4].virtual_adapter && list[5].virtual_adapter && !list[3].virtual_adapter);
    }

    #[test]
    fn virtual_adapters_are_recognised() {
        for name in [
            "docker0",
            "br-1a2b3c",
            "veth12ab",
            "virbr0",
            "vmnet8",
            "vboxnet0",
            "VirtualBox Host-Only Network",
            "VMware Network Adapter VMnet1",
            "vEthernet (Default Switch)",
            "tailscale0",
            "utun3",
            "tun0",
            "tap0",
            "wg0",
            "zt12345",
        ] {
            assert!(looks_virtual(name), "{name}");
        }
        for name in [
            "eth0",
            "enp3s0",
            "wlan0",
            "wlp2s0",
            "Wi-Fi",
            "Ethernet",
            "以太网",
            "en0",
        ] {
            assert!(!looks_virtual(name), "{name}");
        }
    }

    #[test]
    fn notes_say_where_others_can_connect() {
        let list = order_addresses(
            vec![
                a("eth0", [192, 168, 1, 23]),
                a("docker0", [172, 17, 0, 1]),
                a("wlan0", [10, 0, 0, 5]),
            ],
            Some(Ipv4Addr::new(192, 168, 1, 23)),
        );
        let any: SocketAddr = "0.0.0.0:9000".parse().unwrap();
        assert_eq!(
            reachable_note("listening", any, &list),
            "listening on port 9000; other devices can reach it at 192.168.1.23:9000 (eth0), \
             10.0.0.5:9000 (wlan0)"
        );
        assert_eq!(
            reachable_note("listening", "127.0.0.1:9000".parse().unwrap(), &list),
            "listening on 127.0.0.1:9000, for this computer only"
        );
        assert_eq!(
            reachable_note("receiving", "192.168.1.23:5000".parse().unwrap(), &list),
            "receiving on 192.168.1.23:5000"
        );
        assert_eq!(
            reachable_note("listening", any, &[]),
            "listening on port 9000; this computer has no network address yet"
        );
        // Only virtual adapters: they are shown rather than nothing.
        let docker = order_addresses(vec![a("docker0", [172, 17, 0, 1])], None);
        assert!(reachable_note("listening", any, &docker).ends_with("172.17.0.1:9000 (docker0)"));
        // Many adapters: the rest are counted.
        let many: Vec<_> = (1..=6)
            .map(|i| a(&format!("eth{i}"), [10, 0, 0, i]))
            .collect();
        let many = order_addresses(many, None);
        let note = reachable_note("listening", any, &many);
        assert!(note.ends_with("10.0.0.4:9000 (eth4) and 2 more"), "{note}");
    }

    #[test]
    fn this_computers_addresses_can_be_listed() {
        // Whatever the machine has: never loopback, default route first.
        let list = local_addresses();
        assert!(list.iter().all(|a| !a.ip.is_loopback()));
        if let Some(ip) = default_route_ip()
            && list.iter().any(|a| a.ip == ip)
        {
            assert_eq!(list[0].ip, ip);
            assert!(list[0].default_route);
        }
    }
}
