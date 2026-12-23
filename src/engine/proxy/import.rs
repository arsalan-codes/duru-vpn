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

fn link(line: &str, x: bool) -> Result<Node> {
    let (scheme, body) = line.split_once("://").context("scheme")?;
    let protocol = match scheme {
        "ss" => "shadowsocks",
        "hy2" => "hysteria2",
        s => s,
    };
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
                    out["flow"] = json!(get("flow"));
                    user["flow"] = json!(get("flow"));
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
            if protocol == "hysteria2" && !get("obfs").is_empty() {
                out["obfs"] = json!({"type":get("obfs"),"password":get("obfs-password")});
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
            }
            if security == "reality" {
                ensure!(!get("pbk").is_empty(), "missing key");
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

fn safe(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().all(safe),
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
            .any(|s| key.contains(s))
                && (!key.contains("insecure") || v == false)
                && safe(v)
        }),
        _ => true,
    }
}
fn native(out: &Value, x: bool) -> Result<Node> {
    ensure!(safe(out), "unsafe field");
    let kind = out[if x { "protocol" } else { "type" }]
        .as_str()
        .context("protocol")?;
    ensure!(
        matches!(
            kind,
            "vless" | "vmess" | "trojan" | "shadowsocks" | "socks" | "http"
        ) || (!x && matches!(kind, "tuic" | "hysteria2" | "anytls")),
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
        name: name(out["tag"].as_str().unwrap_or(""), kind),
        out: out.clone(),
    })
}
#[cfg(test)]
pub(super) fn parse(text: &str, x: bool, url: Option<String>) -> Result<Feed> {
    parse_for(text, Some(x), url)
}
pub(super) fn parse_for(text: &str, engine: Option<bool>, url: Option<String>) -> Result<Feed> {
    ensure!(text.len() <= LIMIT, "Input exceeds 2 MiB");
    let mut s = text.trim().trim_start_matches('\u{feff}').trim().to_owned();
    if !s.starts_with(['[', '{']) && !s.contains("://") {
        s = decode(&s).unwrap_or_default();
    }
    let mut nodes = vec![];
    let mut skipped = 0;
    let mut add = |r: Result<Node>| match r {
        Ok(n) => nodes.push(n),
        Err(_) => skipped += 1,
    };
    if s.trim().starts_with(['[', '{']) {
        let value: Value = serde_json::from_str(&s).context("Invalid JSON")?;
        for item in value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(&value))
        {
            for v in item["outbounds"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(item))
            {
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
    })
}
