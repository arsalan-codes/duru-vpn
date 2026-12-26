//! Translate personal share links into one outbound. Never import listeners or routing.
use super::{Feed, LIMIT, Node};
use anyhow::{Context, Result, bail, ensure};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use std::collections::HashMap;
use url::Url;

fn decode(s: &str) -> Result<String> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let s = clean.trim_end_matches('=');
    Ok(String::from_utf8(
        STANDARD_NO_PAD
            .decode(s)
            .or_else(|_| URL_SAFE_NO_PAD.decode(s))?,
    )?)
}
fn unescape(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}
fn name(s: &str, default: &str) -> String {
    let n = if s.trim().is_empty() { default } else { s };
    n.chars().filter(|c| !c.is_control()).take(96).collect()
}

fn wg_key(value: &str, what: &str) -> Result<String> {
    use base64::engine::general_purpose::STANDARD;
    let bytes = STANDARD
        .decode(value.trim())
        .with_context(|| format!("{what} is not valid base64"))?;
    ensure!(bytes.len() == 32, "{what} must be a 32-byte WireGuard key");
    Ok(value.trim().to_owned())
}
fn cidr(value: &str, what: &str) -> Result<String> {
    let (addr, prefix) = value
        .trim()
        .split_once('/')
        .with_context(|| format!("{what} must be CIDR, e.g. 10.0.0.2/32"))?;
    let ip: std::net::IpAddr = addr
        .parse()
        .with_context(|| format!("{what} has an invalid address"))?;
    let bits: u32 = prefix
        .parse()
        .with_context(|| format!("{what} has an invalid prefix"))?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    ensure!(bits <= max, "{what} prefix is out of range");
    Ok(format!("{ip}/{bits}"))
}
fn cidr_list(value: &str, what: &str) -> Result<Vec<String>> {
    value
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| cidr(v, what))
        .collect()
}
fn uuid(value: &str) -> Result<()> {
    let parts: Vec<&str> = value.split('-').collect();
    ensure!(
        parts.len() == 5
            && [8, 4, 4, 4, 12]
                .iter()
                .zip(&parts)
                .all(|(n, part)| part.len() == *n && part.chars().all(|c| c.is_ascii_hexdigit())),
        "UUID is malformed"
    );
    Ok(())
}
fn reserved(value: &str) -> Result<Vec<u64>> {
    let bytes: Vec<u64> = value
        .split(',')
        .map(|v| v.trim().parse::<u64>().context("reserved must be 3 bytes"))
        .collect::<Result<_>>()?;
    ensure!(
        bytes.len() == 3 && bytes.iter().all(|b| *b <= 255),
        "reserved must be 3 bytes, e.g. 0,0,0"
    );
    Ok(bytes)
}
fn wireguard_node(
    title: &str,
    private_key: &str,
    address: Vec<String>,
    mtu: Option<u64>,
    peers: Vec<Value>,
) -> Result<Node> {
    ensure!(!address.is_empty(), "WireGuard address is missing");
    ensure!(!peers.is_empty(), "WireGuard peer is missing");
    if let Some(mtu) = mtu {
        ensure!((576..=9000).contains(&mtu), "WireGuard MTU out of range");
    }
    let mut out = json!({
        "type": "wireguard",
        "address": address,
        "private_key": wg_key(private_key, "private key")?,
        "peers": peers,
    });
    if let Some(mtu) = mtu {
        out["mtu"] = json!(mtu);
    }
    let host = out["peers"][0]["address"].as_str().unwrap_or("wireguard");
    Ok(Node {
        name: name(title, host),
        out,
    })
}
fn wg_peer(
    host: &str,
    port: u16,
    public_key: &str,
    preshared: &str,
    allowed: Vec<String>,
    keepalive: Option<u64>,
    reserved_bytes: Option<Vec<u64>>,
) -> Result<Value> {
    ensure!(
        !host.is_empty() && port > 0,
        "WireGuard endpoint is missing"
    );
    let mut peer = json!({
        "address": host,
        "port": port,
        "public_key": wg_key(public_key, "public key")?,
        "allowed_ips": if allowed.is_empty() {
            vec!["0.0.0.0/0".to_owned(), "::/0".to_owned()]
        } else {
            allowed
        },
    });
    if !preshared.is_empty() {
        peer["pre_shared_key"] = json!(wg_key(preshared, "preshared key")?);
    }
    if let Some(keepalive) = keepalive {
        ensure!(keepalive <= 3600, "keepalive out of range");
        if keepalive > 0 {
            peer["persistent_keepalive_interval"] = json!(keepalive);
        }
    }
    if let Some(bytes) = reserved_bytes {
        peer["reserved"] = json!(bytes);
    }
    Ok(peer)
}

/// Standard WireGuard `.conf` profile: one [Interface] and one or more
/// [Peer] sections. DNS and ListenPort are client-irrelevant here and
/// ignored; everything that affects the tunnel is validated.
fn wireguard_conf(text: &str) -> Result<Node> {
    let mut section = "";
    let mut interface: HashMap<String, String> = HashMap::new();
    let mut peers: Vec<HashMap<String, String>> = Vec::new();
    let mut title = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#').or_else(|| line.strip_prefix(';')) {
            if title.is_empty() && !comment.trim().is_empty() {
                title = comment.trim().to_owned();
            }
            continue;
        }
        if line.eq_ignore_ascii_case("[interface]") {
            section = "interface";
            continue;
        }
        if line.eq_ignore_ascii_case("[peer]") {
            section = "peer";
            peers.push(HashMap::new());
            continue;
        }
        let (key, value) = line.split_once('=').context("WireGuard config line")?;
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim().to_owned());
        match section {
            "interface" => {
                interface.insert(key, value);
            }
            "peer" => {
                peers
                    .last_mut()
                    .context("WireGuard peer")?
                    .insert(key, value);
            }
            _ => bail!("WireGuard config must start with [Interface]"),
        }
    }
    let get = |m: &HashMap<String, String>, k: &str| m.get(k).cloned().unwrap_or_default();
    let mut peer_values = Vec::new();
    for peer in &peers {
        let endpoint = get(peer, "endpoint");
        let (host, port) = endpoint
            .rsplit_once(':')
            .context("WireGuard endpoint must be host:port")?;
        peer_values.push(wg_peer(
            host.trim_matches(['[', ']']),
            port.parse().context("WireGuard endpoint port")?,
            &get(peer, "publickey"),
            &get(peer, "presharedkey"),
            cidr_list(&get(peer, "allowedips"), "AllowedIPs")?,
            get(peer, "persistentkeepalive").parse().ok(),
            match get(peer, "reserved") {
                v if v.is_empty() => None,
                v => Some(reserved(&v)?),
            },
        )?);
    }
    wireguard_node(
        &title,
        &get(&interface, "privatekey"),
        cidr_list(&get(&interface, "address"), "Address")?,
        get(&interface, "mtu").parse().ok(),
        peer_values,
    )
}

fn link(line: &str, x: bool) -> Result<Node> {
    let (scheme, body) = line.split_once("://").context("scheme")?;
    let protocol = match scheme {
        "ss" => "shadowsocks",
        "hy2" => "hysteria2",
        "wg" => "wireguard",
        s => s,
    };
    if protocol == "wireguard" {
        // wg://<private-key>@host:port?publickey=..&address=..#name
        // Always runs on sing-box; the private key never leaves the
        // native catalog.
        let u = Url::parse(line)?;
        let q: HashMap<String, String> = u.query_pairs().into_owned().collect();
        let get = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| q.get(*k))
                .cloned()
                .unwrap_or_default()
        };
        let peer = wg_peer(
            u.host_str()
                .context("WireGuard endpoint host")?
                .trim_matches(['[', ']']),
            u.port().context("WireGuard endpoint port")?,
            &get(&["publickey", "publicKey", "public_key"]),
            &get(&["presharedkey", "preSharedKey", "pre_shared_key"]),
            cidr_list(
                &get(&["allowedips", "allowedIps", "allowed_ips"]),
                "allowedips",
            )?,
            get(&["keepalive", "persistentKeepalive"]).parse().ok(),
            match get(&["reserved"]) {
                v if v.is_empty() => None,
                v => Some(reserved(&v)?),
            },
        )?;
        return wireguard_node(
            &unescape(u.fragment().unwrap_or_default()),
            &unescape(u.username()),
            cidr_list(&get(&["address", "local_address"]), "address")?,
            get(&["mtu"]).parse().ok(),
            vec![peer],
        );
    }
    let mut q = HashMap::<String, String>::new();
    let (host, port, secret, title) = if scheme == "vmess" {
        let data: Value = serde_json::from_str(&decode(body)?)?;
        for (k, v) in data.as_object().context("vmess")? {
            q.insert(
                k.clone(),
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string()),
            );
        }
        let take = |k: &str| q.get(k).cloned().unwrap_or_default();
        (
            take("add"),
            take("port").parse::<u16>()?,
            take("id"),
            take("ps"),
        )
    } else {
        let mut value = line.to_string();
        if scheme == "ss" && !body.contains('@') {
            let (raw, label) = body.split_once('#').unwrap_or((body, ""));
            value = format!("ss://{}#{label}", decode(raw)?);
        }
        let u = Url::parse(&value)?;
        q.extend(u.query_pairs().into_owned());
        let mut user = unescape(u.username());
        if let Some(p) = u.password() {
            user.push(':');
            user.push_str(&unescape(p));
        }
        if scheme == "ss" && !user.contains(':') {
            user = decode(&user)?;
        }
        (
            u.host_str()
                .context("host")?
                .trim_matches(['[', ']'])
                .to_owned(),
            u.port().context("port")?,
            user,
            unescape(u.fragment().unwrap_or_default()),
        )
    };
    ensure!(
        !host.is_empty() && port > 0 && !secret.is_empty(),
        "endpoint"
    );
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let or = |k: &str, default: &str| {
        if get(k).is_empty() {
            default.to_owned()
        } else {
            get(k).to_owned()
        }
    };
    ensure!(
        get("plugin").is_empty()
            && ["allowInsecure", "insecure", "skip-cert-verify"]
                .iter()
                .all(|k| matches!(get(k), "" | "0" | "false")),
        "unsafe option"
    );
    let net = if scheme == "vmess" {
        or("net", "tcp")
    } else {
        or("type", "tcp")
    };
    let security = if scheme == "vmess" {
        or("tls", "none")
    } else {
        or(
            "security",
            if matches!(protocol, "trojan" | "tuic" | "hysteria2" | "anytls") {
                "tls"
            } else {
                "none"
            },
        )
    };
    let sni = or("sni", &or("peer", &or("host", &host)));
    let fp = or("fp", "chrome");
    let path = or("path", "/");
    let service = or("serviceName", get("path"));
    let aid = or("aid", "0").parse::<u32>()?;
    let mut out = json!({"type":protocol,"server":host,"server_port":port});
    let mut remote = json!({"address":host,"port":port});
    match protocol {
        "vless" | "vmess" => {
            uuid(&secret)?;
            let mut user = json!({"id":secret});
            out["uuid"] = json!(secret);
            if protocol == "vmess" {
                let cipher = or("scy", "auto");
                user["security"] = json!(cipher);
                user["alterId"] = json!(aid);
                out["security"] = json!(cipher);
                out["alter_id"] = json!(aid);
            } else {
                user["encryption"] = json!(or("encryption", "none"));
                if !x {
                    ensure!(
                        matches!(get("encryption"), "" | "none"),
                        "unsupported encryption"
                    );
                }
                if !get("flow").is_empty() {
                    ensure!(
                        matches!(get("flow"), "xtls-rprx-vision" | "xtls-rprx-vision-udp443"),
                        "unsupported flow"
                    );
                    ensure!(
                        matches!(security.as_str(), "tls" | "reality")
                            && matches!(net.as_str(), "tcp" | "raw"),
                        "xtls-rprx-vision needs TLS or Reality over TCP"
                    );
                    out["flow"] = json!(get("flow"));
                    user["flow"] = json!(get("flow"));
                }
                match get("packetEncoding") {
                    "" => {}
                    "xudp" => out["packet_encoding"] = json!("xudp"),
                    _ => bail!("unsupported packetEncoding"),
                }
            }
            remote["users"] = json!([user]);
        }
        "shadowsocks" | "tuic" => {
            ensure!(protocol != "tuic" || !x, "sing-box required");
            let (id, pass) = secret.split_once(':').context("credentials")?;
            out[if protocol == "tuic" { "uuid" } else { "method" }] = json!(id);
            remote["method"] = json!(id);
            out["password"] = json!(pass);
            remote["password"] = json!(pass);
            if protocol == "tuic" {
                out["congestion_control"] = json!(or("congestion_control", "cubic"));
            }
        }
        "trojan" | "hysteria2" | "anytls" => {
            ensure!(protocol == "trojan" || !x, "sing-box required");
            remote["password"] = json!(secret);
            out["password"] = json!(secret);
            if protocol == "hysteria2" {
                if !get("obfs").is_empty() {
                    ensure!(get("obfs") == "salamander", "unsupported obfs type");
                    let password = or("obfs-password", get("obfsPassword"));
                    ensure!(!password.is_empty(), "obfs password is missing");
                    out["obfs"] = json!({"type":"salamander","password":password});
                }
                // Bandwidth caps: upmbps/downmbps, or up/down in Mbps.
                for (keys, field) in [
                    (["upmbps", "up"], "up_mbps"),
                    (["downmbps", "down"], "down_mbps"),
                ] {
                    let raw = keys.iter().map(|k| get(k)).find(|v| !v.is_empty());
                    if let Some(raw) = raw {
                        let digits: String =
                            raw.chars().take_while(|c| c.is_ascii_digit()).collect();
                        let mbps: u64 = digits.parse().context("bandwidth")?;
                        ensure!((1..=100_000).contains(&mbps), "bandwidth out of range");
                        out[field] = json!(mbps);
                    }
                }
                // Port hopping: mport=20000-30000 or ports=8443,20000-20100
                let ports = or("mport", get("ports"));
                if !ports.is_empty() {
                    let mut ranges = Vec::new();
                    for part in ports.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                        let (a, b) = match part.split_once('-') {
                            Some((a, b)) => (a.parse::<u16>()?, b.parse::<u16>()?),
                            None => {
                                let p = part.parse::<u16>()?;
                                (p, p)
                            }
                        };
                        ensure!(a > 0 && a <= b, "invalid port range");
                        ranges.push(format!("{a}:{b}"));
                    }
                    ensure!(!ranges.is_empty(), "invalid port range");
                    out["server_ports"] = json!(ranges);
                }
                if let Ok(hop) = get("hop-interval").parse::<u64>() {
                    ensure!(hop > 0, "hop-interval out of range");
                    out["hop_interval"] = json!(format!("{hop}s"));
                }
            }
        }
        _ => bail!("protocol"),
    }
    let mut stream = json!({"network":net,"security":security});
    match net.as_str() {
        "tcp" | "raw" => {
            ensure!(
                matches!(get("headerType"), "" | "none"),
                "unsupported TCP header"
            );
        }
        "grpc" => {
            stream["grpcSettings"] =
                json!({"serviceName":service,"multiMode":get("mode")=="multi"});
            out["transport"] = json!({"type":"grpc","service_name":service});
        }
        "ws" | "httpupgrade" | "xhttp" => {
            ensure!(x || net != "xhttp", "xhttp requires Xray");
            let h = or("host", &sni);
            stream[format!("{net}Settings")] = json!({"path":path,"host":h});
            if net == "xhttp" {
                stream["xhttpSettings"]["mode"] = json!(or("mode", "auto"));
            }
            out["transport"] = json!({"type":net,"path":path});
            if net == "ws" {
                out["transport"]["headers"] = json!({"Host":h});
            } else {
                out["transport"]["host"] = json!(h);
            }
        }
        _ => bail!("transport"),
    }
    match security.as_str() {
        "none" => {}
        "tls" | "reality" => {
            let mut tls = json!({"enabled":true,"server_name":sni});
            let mut xt = json!({"serverName":sni,"fingerprint":fp});
            if !get("fp").is_empty() || security == "reality" {
                tls["utls"] = json!({"enabled":true,"fingerprint":fp});
            }
            if !get("alpn").is_empty() {
                let a = json!(get("alpn").split(',').collect::<Vec<_>>());
                tls["alpn"] = a.clone();
                xt["alpn"] = a;
            } else if protocol == "hysteria2" {
                tls["alpn"] = json!(["h3"]);
            }
            if !get("fp").is_empty() {
                ensure!(
                    matches!(
                        get("fp"),
                        "chrome"
                            | "firefox"
                            | "safari"
                            | "ios"
                            | "android"
                            | "edge"
                            | "360"
                            | "qq"
                            | "random"
                            | "randomized"
                    ),
                    "unsupported fingerprint"
                );
            }
            if !get("pinSHA256").is_empty() {
                // Certificate public-key pin, hex or base64 in the link.
                use base64::engine::general_purpose::STANDARD;
                let raw = get("pinSHA256");
                let bytes = if raw.len() == 64 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
                    (0..64)
                        .step_by(2)
                        .map(|i| u8::from_str_radix(&raw[i..i + 2], 16))
                        .collect::<std::result::Result<Vec<_>, _>>()?
                } else {
                    STANDARD.decode(raw).context("pinSHA256")?
                };
                ensure!(bytes.len() == 32, "pinSHA256 must be 32 bytes");
                tls["certificate_public_key_sha256"] = json!([STANDARD.encode(bytes)]);
            }
            if security == "reality" {
                ensure!(
                    matches!(net.as_str(), "tcp" | "raw" | "xhttp"),
                    "Reality needs TCP or XHTTP transport"
                );
                let key = URL_SAFE_NO_PAD
                    .decode(get("pbk").trim_end_matches('='))
                    .context("Reality public key is not valid base64")?;
                ensure!(key.len() == 32, "Reality public key must be 32 bytes");
                ensure!(
                    get("sid").len() <= 16
                        && get("sid").len() % 2 == 0
                        && get("sid").chars().all(|c| c.is_ascii_hexdigit()),
                    "Reality short ID must be even-length hex, at most 8 bytes"
                );
                ensure!(
                    get("spx").is_empty() || get("spx").starts_with('/'),
                    "Reality spiderX must be a path"
                );
                tls["reality"] =
                    json!({"enabled":true,"public_key":get("pbk"),"short_id":get("sid")});
                xt["publicKey"] = json!(get("pbk"));
                xt["shortId"] = json!(get("sid"));
                xt["spiderX"] = json!(get("spx"));
            }
            out["tls"] = tls;
            stream[format!("{security}Settings")] = xt;
        }
        _ => bail!("security"),
    }
    if x {
        let settings = if matches!(protocol, "vmess" | "vless") {
            json!({"vnext":[remote]})
        } else {
            json!({"servers":[remote]})
        };
        out = json!({"protocol":protocol,"settings":settings,"streamSettings":stream});
    }
    Ok(Node {
        name: name(&title, &host),
        out,
    })
}

fn safe_inner(v: &Value, wireguard: bool) -> bool {
    match v {
        Value::Array(a) => a.iter().all(|v| safe_inner(v, wireguard)),
        Value::Object(o) => o.iter().all(|(k, v)| {
            let key = k.to_ascii_lowercase().replace(['-', '_'], "");
            ![
                "file",
                "pathfile",
                "plugin",
                "certificate",
                "keylog",
                "detour",
                "proxysettings",
                "sockopt",
                "dialerproxy",
                "routingmark",
                "bindinterface",
                "resolver",
                "sendthrough",
                "dialeroptions",
                "downloadsettings",
                "echconfigpath",
                "privatekey",
                "realitykey",
                "brutal",
                "packetaddr",
                "fragment",
                "addressresolver",
                "interface",
                "reuseaddr",
                "tlsfragment",
            ]
            .iter()
            .any(|s| key.contains(s) && !(wireguard && *s == "privatekey"))
                && (!key.contains("insecure") || v == false)
                && safe_inner(v, wireguard)
        }),
        _ => true,
    }
}
fn native(out: &Value, x: bool) -> Result<Node> {
    let kind = out[if x { "protocol" } else { "type" }]
        .as_str()
        .context("protocol")?
        .to_owned();
    ensure!(safe_inner(out, kind == "wireguard"), "unsafe field");
    // WireGuard is stored once, in sing-box endpoint form, whichever
    // core's JSON the user pasted.
    if kind == "wireguard" {
        return native_wireguard(out, x);
    }
    ensure!(
        matches!(
            kind.as_str(),
            "vless" | "vmess" | "trojan" | "shadowsocks" | "socks" | "http"
        ) || (!x && matches!(kind.as_str(), "tuic" | "hysteria2" | "anytls")),
        "protocol"
    );
    if x {
        ensure!(out["settings"].is_object(), "settings");
        ensure!(
            out["streamSettings"].is_null() || out["streamSettings"].is_object(),
            "stream settings"
        );
    } else {
        ensure!(
            out["server"].is_string()
                && out["server_port"]
                    .as_u64()
                    .is_some_and(|p| (1..=65535).contains(&p)),
            "endpoint"
        );
    }
    Ok(Node {
        name: name(out["tag"].as_str().unwrap_or(""), &kind),
        out: out.clone(),
    })
}

fn native_wireguard(out: &Value, x: bool) -> Result<Node> {
    let title = out["tag"].as_str().unwrap_or("");
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| i.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    if x {
        // Xray outbound: settings{secretKey,address,peers[{publicKey,
        // endpoint,allowedIPs,preSharedKey,keepAlive}],mtu,reserved}
        let settings = &out["settings"];
        let mut peers = Vec::new();
        for peer in settings["peers"].as_array().context("WireGuard peers")? {
            let endpoint = peer["endpoint"].as_str().context("WireGuard endpoint")?;
            let (host, port) = endpoint
                .rsplit_once(':')
                .context("WireGuard endpoint must be host:port")?;
            peers.push(wg_peer(
                host.trim_matches(['[', ']']),
                port.parse().context("WireGuard endpoint port")?,
                peer["publicKey"].as_str().unwrap_or_default(),
                peer["preSharedKey"].as_str().unwrap_or_default(),
                cidr_list(&strings(&peer["allowedIPs"]).join(","), "allowedIPs")?,
                peer["keepAlive"].as_u64(),
                peer["reserved"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()),
            )?);
        }
        return wireguard_node(
            title,
            settings["secretKey"].as_str().unwrap_or_default(),
            cidr_list(&strings(&settings["address"]).join(","), "address")?,
            settings["mtu"].as_u64(),
            peers,
        );
    }
    if out["peers"].is_array() {
        // sing-box endpoint form: validate and store as-is.
        let mut peers = Vec::new();
        for peer in out["peers"].as_array().context("WireGuard peers")? {
            peers.push(wg_peer(
                peer["address"].as_str().unwrap_or_default(),
                u16::try_from(peer["port"].as_u64().unwrap_or_default())
                    .context("WireGuard endpoint port")?,
                peer["public_key"].as_str().unwrap_or_default(),
                peer["pre_shared_key"].as_str().unwrap_or_default(),
                cidr_list(&strings(&peer["allowed_ips"]).join(","), "allowed_ips")?,
                peer["persistent_keepalive_interval"].as_u64(),
                peer["reserved"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()),
            )?);
        }
        return wireguard_node(
            title,
            out["private_key"].as_str().unwrap_or_default(),
            cidr_list(&strings(&out["address"]).join(","), "address")?,
            out["mtu"].as_u64(),
            peers,
        );
    }
    // Legacy sing-box outbound form.
    let peer = wg_peer(
        out["server"].as_str().unwrap_or_default(),
        u16::try_from(out["server_port"].as_u64().unwrap_or_default())
            .context("WireGuard endpoint port")?,
        out["peer_public_key"].as_str().unwrap_or_default(),
        out["pre_shared_key"].as_str().unwrap_or_default(),
        cidr_list(&strings(&out["allowed_ips"]).join(","), "allowed_ips")?,
        out["persistent_keepalive_interval"].as_u64(),
        out["reserved"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()),
    )?;
    let address = if out["local_address"].is_array() {
        strings(&out["local_address"])
    } else {
        strings(&out["address"])
    };
    wireguard_node(
        title,
        out["private_key"].as_str().unwrap_or_default(),
        cidr_list(&address.join(","), "address")?,
        out["mtu"].as_u64(),
        vec![peer],
    )
}
#[cfg(test)]
pub(super) fn parse(text: &str, x: bool, url: Option<String>) -> Result<Feed> {
    parse_for(text, Some(x), url)
}
pub(super) fn parse_for(text: &str, engine: Option<bool>, url: Option<String>) -> Result<Feed> {
    ensure!(text.len() <= LIMIT, "Input exceeds 2 MiB");
    let mut s = text.trim().trim_start_matches('\u{feff}').trim().to_owned();
    if !s.starts_with(['[', '{'])
        && !s.contains("://")
        && !s.to_ascii_lowercase().contains("[interface]")
    {
        s = decode(&s).unwrap_or_default();
    }
    let mut nodes = vec![];
    let mut skipped = 0;
    let mut add = |r: Result<Node>| match r {
        Ok(n) => nodes.push(n),
        Err(_) => skipped += 1,
    };
    if s.to_ascii_lowercase().contains("[interface]") {
        add(wireguard_conf(&s));
    } else if s.trim().starts_with(['[', '{']) {
        let value: Value = serde_json::from_str(&s).context("Invalid JSON")?;
        for item in value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(&value))
        {
            let groups: Vec<&Value> = ["outbounds", "endpoints"]
                .iter()
                .filter_map(|k| item[*k].as_array())
                .flatten()
                .collect();
            let items = if groups.is_empty() {
                vec![item]
            } else {
                groups
            };
            for v in items {
                add(native(
                    v,
                    engine.unwrap_or_else(|| v.get("protocol").is_some()),
                ));
            }
        }
    } else {
        for line in s
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            add(match engine {
                Some(x) => link(line, x),
                None => link(line, true).or_else(|_| link(line, false)),
            });
        }
    }
    ensure!(
        !nodes.is_empty(),
        "No supported servers. Check the engine, format and TLS options."
    );
    ensure!(nodes.len() <= 2048, "Too many servers");
    Ok(Feed {
        nodes,
        skipped,
        url,
        title: None,
        renamed: false,
        usage: None,
        updated_at: super::super::unix_now(),
        update_interval_h: None,
        support_url: None,
        web_page_url: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const PRIV: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
    const PUB: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=";
    const PSK: &str = "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=";
    const UUID: &str = "c772aeb1-2dbb-41fd-9854-08045cee5d14";
    const PBK: &str = "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk";

    #[test]
    fn vless_reality_full_params_both_cores() {
        let link = format!(
            "vless://{UUID}@node.example:443?security=reality&pbk={PBK}&sid=0123abcd&spx=%2Fpath&fp=firefox&sni=www.example.com&flow=xtls-rprx-vision&type=tcp#Reality"
        );
        let x = parse(&link, true, None).unwrap();
        let xt = &x.nodes[0].out["streamSettings"]["realitySettings"];
        assert_eq!(xt["publicKey"], PBK);
        assert_eq!(xt["shortId"], "0123abcd");
        assert_eq!(xt["spiderX"], "/path");
        assert_eq!(xt["fingerprint"], "firefox");
        assert_eq!(
            x.nodes[0].out["settings"]["vnext"][0]["users"][0]["flow"],
            "xtls-rprx-vision"
        );
        let s = parse(&link, false, None).unwrap();
        let tls = &s.nodes[0].out["tls"];
        assert_eq!(tls["reality"]["public_key"], PBK);
        assert_eq!(tls["reality"]["short_id"], "0123abcd");
        assert_eq!(tls["utls"]["fingerprint"], "firefox");
        assert_eq!(s.nodes[0].out["flow"], "xtls-rprx-vision");
    }

    #[test]
    fn vless_reality_rejects_bad_params() {
        for link in [
            format!("vless://not-a-uuid@node.example:443?security=tls"),
            format!("vless://{UUID}@node.example:443?security=reality&pbk=short"),
            format!("vless://{UUID}@node.example:443?security=reality&pbk={PBK}&sid=xyz"),
            format!("vless://{UUID}@node.example:443?security=reality&pbk={PBK}&type=ws"),
            format!("vless://{UUID}@node.example:443?security=tls&flow=xtls-rprx-direct"),
            format!("vless://{UUID}@node.example:443?security=none&flow=xtls-rprx-vision"),
            format!("vless://{UUID}@node.example:443?security=tls&fp=netscape"),
        ] {
            assert!(parse(&link, true, None).is_err(), "{link}");
            assert!(parse(&link, false, None).is_err(), "{link}");
        }
    }

    #[test]
    fn hysteria2_full_params() {
        let link = "hysteria2://secret@node.example:443?sni=node.example&obfs=salamander&obfs-password=obfspw&upmbps=50&downmbps=200&mport=20000-30000&hop-interval=30#Hy2";
        let f = parse(link, false, None).unwrap();
        let out = &f.nodes[0].out;
        assert_eq!(out["type"], "hysteria2");
        assert_eq!(out["obfs"]["type"], "salamander");
        assert_eq!(out["obfs"]["password"], "obfspw");
        assert_eq!(out["up_mbps"], 50);
        assert_eq!(out["down_mbps"], 200);
        assert_eq!(out["server_ports"], json!(["20000:30000"]));
        assert_eq!(out["hop_interval"], "30s");
        assert_eq!(out["tls"]["alpn"], json!(["h3"]));
        // Xray cannot run Hysteria2.
        assert!(parse(link, true, None).is_err());
        for bad in [
            "hysteria2://secret@node.example:443?obfs=unknown&obfs-password=x",
            "hysteria2://secret@node.example:443?obfs=salamander",
            "hysteria2://secret@node.example:443?insecure=1",
            "hysteria2://secret@node.example:443?mport=30000-20000",
        ] {
            assert!(parse(bad, false, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn wireguard_link_conf_and_native_forms() {
        let enc = |k: &str| {
            k.replace('+', "%2B")
                .replace('/', "%2F")
                .replace('=', "%3D")
        };
        let link = format!(
            "wg://{}@node.example:51820?publickey={}&presharedkey={}&address=10.0.0.2/32,fd00::2/128&allowedips=0.0.0.0/0,::/0&mtu=1280&reserved=1,2,3&keepalive=25#WG",
            enc(PRIV),
            enc(PUB),
            enc(PSK)
        );
        let f = parse(&link, false, None).unwrap();
        let out = &f.nodes[0].out;
        assert_eq!(out["type"], "wireguard");
        assert_eq!(out["private_key"], PRIV);
        assert_eq!(out["mtu"], 1280);
        assert_eq!(out["address"], json!(["10.0.0.2/32", "fd00::2/128"]));
        assert_eq!(out["peers"][0]["public_key"], PUB);
        assert_eq!(out["peers"][0]["pre_shared_key"], PSK);
        assert_eq!(out["peers"][0]["reserved"], json!([1, 2, 3]));
        assert_eq!(out["peers"][0]["persistent_keepalive_interval"], 25);

        let conf = format!(
            "# My WG\n[Interface]\nPrivateKey = {PRIV}\nAddress = 10.0.0.2/32\nMTU = 1420\nDNS = 1.1.1.1\n\n[Peer]\nPublicKey = {PUB}\nPresharedKey = {PSK}\nEndpoint = node.example:51820\nAllowedIPs = 0.0.0.0/0, ::/0\nPersistentKeepalive = 25\n"
        );
        let f = parse(&conf, false, None).unwrap();
        assert_eq!(f.nodes[0].name, "My WG");
        assert_eq!(f.nodes[0].out["mtu"], 1420);
        assert_eq!(f.nodes[0].out["peers"][0]["port"], 51820);

        // sing-box endpoint JSON and Xray outbound JSON normalize alike.
        let sb = json!({"endpoints":[{"type":"wireguard","tag":"SB","mtu":1280,
            "address":["10.0.0.2/32"],"private_key":PRIV,
            "peers":[{"address":"node.example","port":51820,"public_key":PUB,
                      "allowed_ips":["0.0.0.0/0"]}]}]});
        let f = parse(&sb.to_string(), false, None).unwrap();
        assert_eq!(f.nodes[0].name, "SB");
        let xr = json!({"protocol":"wireguard","tag":"XR","settings":{
            "secretKey":PRIV,"address":["10.0.0.2/32"],"mtu":1280,
            "peers":[{"publicKey":PUB,"endpoint":"node.example:51820",
                      "allowedIPs":["0.0.0.0/0"],"keepAlive":25}]}});
        let f = parse(&xr.to_string(), true, None).unwrap();
        assert_eq!(f.nodes[0].out["type"], "wireguard");
        assert_eq!(
            f.nodes[0].out["peers"][0]["persistent_keepalive_interval"],
            25
        );
    }

    #[test]
    fn wireguard_rejects_bad_keys_and_addresses() {
        for bad in [
            "wg://short@node.example:51820?publickey=x&address=10.0.0.2/32".to_owned(),
            format!(
                "[Interface]\nPrivateKey = {PRIV}\nAddress = 10.0.0.2\n[Peer]\nPublicKey = {PUB}\nEndpoint = node.example:51820\n"
            ),
            format!(
                "[Interface]\nPrivateKey = {PRIV}\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = short\nEndpoint = node.example:51820\n"
            ),
            format!(
                "[Interface]\nPrivateKey = {PRIV}\nAddress = 10.0.0.2/32\nMTU = 100\n[Peer]\nPublicKey = {PUB}\nEndpoint = node.example:51820\n"
            ),
        ] {
            assert!(parse(&bad, false, None).is_err(), "{bad}");
        }
    }
}
