//! 局域网访问地址发现与离线二维码生成（供页头"手机扫码"使用）。

use axum::extract::Query;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

fn is_lan(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_broadcast()
        && !ip.is_multicast()
        && !(o[0] == 169 && o[1] == 254) // APIPA
        && !(o[0] == 255 && o[1] == 255)
}

fn primary_ip() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?; // 仅确定路由，不发送数据包
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if is_lan(v4) => Some(v4),
        _ => None,
    }
}

fn collect_ips() -> Vec<Ipv4Addr> {
    let mut set = BTreeSet::new();
    if let Some(ip) = primary_ip() {
        set.insert(ip);
    }
    #[cfg(windows)]
    if let Ok(out) = std::process::Command::new("ipconfig").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if !line.to_lowercase().contains("ipv4") {
                continue;
            }
            if let Some(part) = line.split(':').nth(1) {
                for tok in part.split_whitespace() {
                    if let Ok(ip) = tok.parse::<Ipv4Addr>() {
                        if is_lan(ip) {
                            set.insert(ip);
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    if let Ok(out) = std::process::Command::new("hostname").arg("-I").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        for tok in text.split_whitespace() {
            if let Ok(ip) = tok.parse::<Ipv4Addr>() {
                if is_lan(ip) {
                    set.insert(ip);
                }
            }
        }
    }
    let mut list: Vec<Ipv4Addr> = set.into_iter().collect();
    // 常见家用/办公网段优先
    let rank = |ip: Ipv4Addr| -> u8 {
        let o = ip.octets();
        if o[0] == 192 && o[1] == 168 {
            0
        } else if o[0] == 10 {
            1
        } else if o[0] == 172 && (16..=31).contains(&o[1]) {
            2
        } else {
            3
        }
    };
    list.sort_by_key(|ip| (rank(*ip), *ip));
    // 默认路由出口 IP 是本机访问局域网的实际网卡，置顶优先
    if let Some(primary) = primary_ip() {
        if let Some(pos) = list.iter().position(|&ip| ip == primary) {
            list.remove(pos);
            list.insert(0, primary);
        }
    }
    list
}

fn scheme_and_port(headers: &HeaderMap) -> (&'static str, u16) {
    let https = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("https"))
        .unwrap_or_else(|| {
            std::env::var("HTTPS_ENABLED")
                .map(|v| v != "false" && v != "0")
                .unwrap_or(true)
        });
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let port = host
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .or_else(|| {
            std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse::<u16>().ok())
        })
        .unwrap_or(if https { 443 } else { 80 });
    (if https { "https" } else { "http" }, port)
}

/// GET /api/lan-info —— 返回可供手机访问的局域网地址列表。
pub async fn lan_info(headers: HeaderMap) -> Json<serde_json::Value> {
    let (scheme, port) = scheme_and_port(&headers);
    let urls: Vec<String> = collect_ips()
        .into_iter()
        .map(|ip| format!("{}://{}:{}/", scheme, ip, port))
        .collect();
    let primary = urls.first().cloned().unwrap_or_default();
    Json(json!({ "primary": primary, "urls": urls, "port": port, "https": scheme == "https" }))
}

/// GET /api/lan-qr?url=... —— 离线生成 SVG 二维码，不依赖外部 CDN。
pub async fn lan_qr(Query(q): Query<std::collections::HashMap<String, String>>) -> Response {
    let url = q.get("url").cloned().unwrap_or_default();
    if url.len() > 300 || !(url.starts_with("https://") || url.starts_with("http://")) {
        return (StatusCode::BAD_REQUEST, "invalid url").into_response();
    }
    let code = match qrcode::QrCode::new(&url) {
        Ok(c) => c,
        Err(_) => return (StatusCode::BAD_REQUEST, "qrcode too large").into_response(),
    };
    use qrcode::render::svg;
    let svg = code
        .render::<svg::Color>()
        .min_dimensions(240, 240)
        .dark_color(svg::Color("#1f4e79"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build();
    (
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        svg,
    )
        .into_response()
}
