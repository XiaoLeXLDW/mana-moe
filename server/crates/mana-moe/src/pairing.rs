//! The tray and CLI share both the address order and the exact QR payload.
use anyhow::{Context, Result};
use reqwest::Url;
use serde_json::Value;
use std::{env, net::Ipv4Addr};

pub struct Candidate {
    pub name: String,
    pub lan: String,
    pub label: String,
    pub uri: String,
}

struct Address {
    ip: Ipv4Addr,
    priority: u8,
    metric: u32,
    label: &'static str,
}

fn classify(ip: Ipv4Addr, link: &str, gateway: bool, description: &str) -> (u8, &'static str) {
    let desc = description.to_ascii_lowercase();
    if ip.is_loopback() || link == "loopback" {
        (7, "仅本机")
    } else if ip.is_link_local() {
        (6, "链路本地")
    } else if matches!(ip.octets(), [198, 18 | 19, ..]) {
        (5, "测试网段 / Fake-IP")
    } else if desc.contains("tailscale") || matches!(ip.octets(), [100, 64..=127, ..]) {
        (3, "Tailscale / CGNAT")
    } else if link == "tunnel"
        || [
            "hyper-v",
            "vethernet",
            "wsl",
            "virtual",
            "vmware",
            "tap",
            "tun",
            "wireguard",
            "zerotier",
            "clash",
            "mihomo",
            "vpn",
        ]
        .iter()
        .any(|s| desc.contains(s))
    {
        (4, "虚拟网卡")
    } else {
        match (link, gateway) {
            ("wifi", true) => (0, "Wi-Fi · 默认网关"),
            ("ethernet", true) => (0, "以太网 · 默认网关"),
            ("wifi", false) => (1, "Wi-Fi · 无网关"),
            ("ethernet", false) => (1, "以太网 · 无网关"),
            _ => (2, "其他网络"),
        }
    }
}

#[cfg(windows)]
fn adapters(_: &str) -> Vec<Address> {
    use windows_sys::Win32::{
        Foundation::ERROR_BUFFER_OVERFLOW,
        NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
        Networking::WinSock::{AF_INET, IpDadStatePreferred, SOCKADDR_IN},
    };

    // SAFETY: callers supply null or NUL-terminated strings from the live adapter buffer.
    unsafe fn wide(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe {
            let mut n = 0;
            while *ptr.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr, n))
        }
    }

    let mut out = Vec::new();
    let mut bytes = 15 * 1024;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    for _ in 0..3 {
        // SAFETY: the aligned allocation covers 'bytes' and remains fixed while traversing
        // the returned lists. AF_INET restricts the unicast sockets to SOCKADDR_IN.
        let mut buf = vec![0u64; (bytes as usize).div_ceil(size_of::<u64>())];
        let mut next = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        unsafe {
            match GetAdaptersAddresses(AF_INET.into(), flags, std::ptr::null(), next, &mut bytes) {
                ERROR_BUFFER_OVERFLOW => continue,
                0 => (),
                _ => break,
            }
            while let Some(adapter) = next.as_ref() {
                next = adapter.Next;
                if adapter.OperStatus != IfOperStatusUp {
                    continue;
                }
                let link = match adapter.IfType {
                    IF_TYPE_ETHERNET_CSMACD => "ethernet",
                    IF_TYPE_IEEE80211 => "wifi",
                    IF_TYPE_PPP | IF_TYPE_TUNNEL => "tunnel",
                    IF_TYPE_SOFTWARE_LOOPBACK => "loopback",
                    _ => "",
                };
                let desc = format!(
                    "{} {}",
                    wide(adapter.FriendlyName),
                    wide(adapter.Description)
                );
                let gateway = !adapter.FirstGatewayAddress.is_null();
                let mut item = adapter.FirstUnicastAddress;
                while let Some(addr) = item.as_ref() {
                    item = addr.Next;
                    if addr.DadState != IpDadStatePreferred {
                        continue;
                    }
                    let Some(sock) = addr.Address.lpSockaddr.cast::<SOCKADDR_IN>().as_ref() else {
                        continue;
                    };
                    let ip = Ipv4Addr::from(sock.sin_addr.S_un.S_addr.to_ne_bytes());
                    let (priority, label) = classify(ip, link, gateway, &desc);
                    out.push(Address {
                        ip,
                        priority,
                        metric: adapter.Ipv4Metric,
                        label,
                    });
                }
            }
        }
        break;
    }
    out
}

#[cfg(not(windows))]
fn adapters(name: &str) -> Vec<Address> {
    use std::net::{IpAddr, ToSocketAddrs};
    (name, 0)
        .to_socket_addrs()
        .into_iter()
        .flatten()
        .filter_map(|addr| {
            let IpAddr::V4(ip) = addr.ip() else {
                return None;
            };
            let (priority, label) = classify(ip, "", false, "");
            Some(Address {
                ip,
                priority,
                metric: 0,
                label,
            })
        })
        .collect()
}

fn ranked(mut addresses: Vec<Address>) -> Vec<(String, &'static str)> {
    addresses.sort_by_key(|a| (a.priority, a.metric, a.ip));
    let mut seen = std::collections::HashSet::new();
    addresses
        .into_iter()
        .filter(|a| !a.ip.is_unspecified() && seen.insert(a.ip))
        .map(|a| (a.ip.to_string(), a.label))
        .collect()
}

fn remote(relay: &Value, token: &str) -> Option<Url> {
    // The phone has just one bearer token for both endpoints.
    if relay["enabled"] != true
        || !(relay["token"].is_null() || relay["token"] == "" || relay["token"] == token)
    {
        return None;
    }
    crate::relay::parse_url(relay["url"].as_str()?).ok()
}

fn pairing_uri(lan: &str, remote: Option<&Url>, token: &str, name: &str) -> String {
    let mut url = Url::parse("manamoe://pair").unwrap();
    let mut query = url.query_pairs_mut();
    query.append_pair("v", "1").append_pair("lan", lan);
    if let Some(base) = remote {
        query.append_pair("remote", base.as_str().trim_end_matches('/'));
    }
    query.append_pair("token", token).append_pair("name", name);
    drop(query);
    url.into()
}

pub fn candidates(cfg: &Value) -> Result<Vec<Candidate>> {
    crate::relay::validate_config(cfg)?;
    let token = cfg["server"]["token"].as_str().context("missing token")?;
    let name = env::var("COMPUTERNAME")
        .or_else(|_| env::var("HOSTNAME"))
        .unwrap_or_else(|_| "ManaMoe".to_owned());
    let port = crate::port(cfg)?;
    let host = cfg["server"]["host"].as_str().unwrap_or("0.0.0.0");
    let mut hosts = match host {
        "0.0.0.0" | "::" => ranked(adapters(&name)),
        "localhost" | "::1" | "127.0.0.1" => vec![(
            if host == "::1" { "[::1]" } else { host }.to_owned(),
            "仅本机",
        )],
        _ if host.contains(':') => vec![(format!("[{host}]"), "指定地址")],
        _ => vec![(host.to_owned(), "指定地址")],
    };
    if hosts.is_empty() {
        hosts.push((name.clone(), "主机名"));
    }
    let remote = remote(&cfg["relay"], token);
    Ok(hosts
        .into_iter()
        .map(|(host, label)| {
            let lan = format!("http://{host}:{port}");
            Candidate {
                name: name.clone(),
                uri: pairing_uri(&lan, remote.as_ref(), token, &name),
                lan,
                label: label.to_owned(),
            }
        })
        .collect())
}

pub fn pair(cfg: &Value, show: bool) -> Result<()> {
    let choices = candidates(cfg)?;
    let token = cfg["server"]["token"].as_str().unwrap();
    println!("PC     {}", choices[0].name);
    println!("Token  {}", if show { token } else { "****" });
    for (i, c) in choices.iter().enumerate() {
        let mark = if i == 0 { "默认" } else { "备选" };
        println!("LAN    {}  [{mark} · {}]", c.lan, c.label);
        if show {
            println!("{}", c.uri);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gateway_and_physical_adapter_precede_virtual_and_special_ranges() {
        let data = [
            ("127.0.0.1", "loopback", false, "", 1),
            ("198.19.1.1", "ethernet", true, "Clash", 1),
            ("169.254.1.1", "ethernet", true, "", 1),
            ("10.0.0.9", "tunnel", true, "WireGuard", 1),
            ("172.25.1.1", "ethernet", true, "vEthernet (WSL)", 2),
            ("100.70.1.1", "tunnel", true, "", 1),
            ("10.0.0.2", "ethernet", false, "", 1),
            ("192.168.99.2", "wifi", true, "Wi-Fi", 25),
            ("172.20.1.3", "ethernet", true, "Realtek", 15),
        ];
        let hosts = ranked(
            data.into_iter()
                .map(|(ip, link, gateway, desc, metric)| {
                    let ip = ip.parse().unwrap();
                    let (priority, label) = classify(ip, link, gateway, desc);
                    Address {
                        ip,
                        priority,
                        metric,
                        label,
                    }
                })
                .collect(),
        );
        assert_eq!(
            hosts.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(),
            [
                "172.20.1.3",
                "192.168.99.2",
                "10.0.0.2",
                "100.70.1.1",
                "10.0.0.9",
                "172.25.1.1",
                "198.19.1.1",
                "169.254.1.1",
                "127.0.0.1"
            ]
        );
        assert!(hosts[3].1.contains("Tailscale"));
        assert!(hosts[5].1.contains("虚拟"));
    }

    #[test]
    fn remote_requires_shared_token_and_safe_url() {
        let token = "a+&=";
        let mut relay = json!({"enabled":true, "url":"https://example.invalid/r/"});
        assert!(remote(&relay, token).is_some());
        for t in ["", token, "another"] {
            relay["token"] = json!(t);
            let url = remote(&relay, token);
            let uri = pairing_uri("http://10.0.0.1:18746", url.as_ref(), token, "电脑 & PC");
            let decoded = Url::parse(&uri).unwrap();
            let params = decoded
                .query_pairs()
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(params["name"], "电脑 & PC");
            assert_eq!(params["token"], token);
            if t == "another" {
                assert!(!params.contains_key("remote"));
                assert!(!uri.contains(t));
            } else {
                assert_eq!(params["remote"], "https://example.invalid/r");
            }
        }
        relay["token"] = json!(token);
        relay["enabled"] = json!(false);
        assert!(remote(&relay, token).is_none());
        relay["enabled"] = json!(true);
        relay["url"] = json!("https://example.invalid/?token=hidden");
        assert!(remote(&relay, token).is_none());
        relay["url"] = json!("http://example.invalid/");
        assert!(remote(&relay, token).is_none());
        assert!(candidates(&json!({"relay":relay,"server":{"token":token}})).is_err());
    }
}
