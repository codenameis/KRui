//! SSRF public-IP validation, DNS resolver guard, and redirect URL resolution helpers.

use krui_ui_types::is_remote_url;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

#[derive(Debug, Default)]
pub(super) struct PublicIpResolver {
    inner: DefaultResolver,
}

impl Resolver for PublicIpResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addrs = self.inner.resolve(uri, config, timeout)?;
        if addrs.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        for addr in &addrs {
            if !is_public_ip(addr.ip()) {
                return Err(ureq::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("Blocked non-public IP target `{}`", addr.ip()),
                )));
            }
        }
        Ok(addrs)
    }
}

pub(super) fn validate_http_target_syntax(url: &str) -> Result<(), String> {
    if !is_remote_url(url) {
        return Err(format!("Blocked non-http(s) target `{url}`"));
    }
    let (host, port, is_bracketed_ipv6) = parse_host_and_port(url)?;
    if !matches!(port, 80 | 443) {
        return Err(format!("Blocked disallowed TCP port `{port}` in `{url}`"));
    }
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if is_blocked_hostname(&normalized) {
        return Err(format!("Blocked internal hostname `{host}`"));
    }
    if is_bracketed_ipv6 {
        let ip6 = normalized
            .parse::<Ipv6Addr>()
            .map_err(|_| format!("Blocked malformed IPv6 host `{host}`"))?;
        return if is_public_ipv6(ip6) {
            Ok(())
        } else {
            Err(format!("Blocked non-public IP target `{ip6}`"))
        };
    }
    if let Ok(ip) = normalized.parse::<IpAddr>() {
        return if is_public_ip(ip) {
            Ok(())
        } else {
            Err(format!("Blocked non-public IP target `{ip}`"))
        };
    }
    if is_noncanonical_ipv4_host(&normalized) {
        return Err(format!("Blocked non-canonical IPv4 host `{host}`"));
    }
    Ok(())
}

fn is_ipv4_numeric_part(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if let Some(hex) = label
        .strip_prefix("0x")
        .or_else(|| label.strip_prefix("0X"))
    {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    label.bytes().all(|b| b.is_ascii_digit())
}

fn is_noncanonical_ipv4_host(normalized: &str) -> bool {
    let parts: Vec<&str> = normalized.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    parts.iter().all(|p| is_ipv4_numeric_part(p))
        || parts.last().is_some_and(|p| is_ipv4_numeric_part(p))
}

fn is_blocked_hostname(normalized: &str) -> bool {
    matches!(
        normalized,
        "localhost" | "localhost.localdomain" | "ip6-localhost" | "ip6-loopback"
    ) || normalized.ends_with(".localhost")
        || normalized.ends_with(".local")
        || normalized.ends_with(".internal")
}

fn parse_host_and_port(url: &str) -> Result<(String, u16, bool), String> {
    let (default_port, rest) = if url
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        (443_u16, url.get(8..).unwrap_or(""))
    } else if url
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
    {
        (80_u16, url.get(7..).unwrap_or(""))
    } else {
        return Err(format!("Unsupported URL scheme `{url}`"));
    };
    let authority = rest.split(&['/', '?', '#'][..]).next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(after_open) = host_port.strip_prefix('[') {
        let (ip6, tail) = after_open
            .split_once(']')
            .ok_or_else(|| format!("Malformed IPv6 host in `{url}`"))?;
        let port = if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| format!("Invalid port in `{url}`"))?
        } else {
            default_port
        };
        return Ok((ip6.to_string(), port, true));
    }
    if let Some((h, p)) = host_port.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| format!("Invalid port in `{url}`"))?;
        return Ok((h.to_string(), port, false));
    }
    if host_port.is_empty() {
        return Err(format!("Missing host in `{url}`"));
    }
    Ok((host_port.to_string(), default_port, false))
}

pub(super) fn resolve_redirect_url(base: &str, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() {
        return Ok(base.to_string());
    }
    let base_is_https = base
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    if is_remote_url(loc) {
        let loc_is_http = loc
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"));
        if base_is_https && loc_is_http {
            return Err(format!(
                "Blocked HTTPS to HTTP redirect downgrade to `{loc}`"
            ));
        }
        return Ok(loc.to_string());
    }
    let scheme_end = base
        .find("://")
        .ok_or_else(|| format!("Malformed base URL `{base}`"))?;
    let scheme = base.get(..scheme_end).unwrap_or("");
    if let Some(rest) = loc.strip_prefix("//") {
        return Ok(format!("{scheme}://{rest}"));
    }
    let after_scheme = base.get(scheme_end + 3..).unwrap_or("");
    let origin_len = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let origin = base.get(..scheme_end + 3 + origin_len).unwrap_or(base);
    if loc.starts_with('/') {
        return Ok(format!("{origin}{loc}"));
    }
    let path_and_tail = after_scheme.get(origin_len..).unwrap_or("");
    let path_no_frag = path_and_tail
        .split_once('#')
        .map_or(path_and_tail, |(p, _)| p);
    let path_only = path_no_frag
        .split_once('?')
        .map_or(path_no_frag, |(p, _)| p);
    if loc.starts_with('?') {
        return Ok(format!("{origin}{path_only}{loc}"));
    }
    if loc.starts_with('#') {
        return Ok(format!("{origin}{path_no_frag}{loc}"));
    }
    let dir = path_only.rsplit_once('/').map_or("", |(d, _)| d);
    Ok(format!("{origin}{dir}/{loc}"))
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_this_net = o[0] == 0;
    let is_ietf_proto = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let is_6to4_relay = o[0] == 192 && o[1] == 88 && o[2] == 99;
    let is_cgnat = o[0] == 100 && (64..=127).contains(&o[1]);
    let is_bench = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    !(is_this_net
        || is_ietf_proto
        || is_6to4_relay
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || is_cgnat
        || is_bench
        || o[0] >= 240)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let s = ip.segments();
    let is_v4_compat = s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0;
    let is_v4_translated =
        s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0xffff && s[5] == 0;
    let is_discard = s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0;
    let is_nat64 = s[0] == 0x0064 && s[1] == 0xff9b;
    let is_6to4 = s[0] == 0x2002;
    let is_teredo = s[0] == 0x2001 && (s[1] & 0xfe00) == 0x0000;
    let is_reserved_3fff = s[0] == 0x3fff && (s[1] & 0xf000) == 0x0000;
    let is_srv6_5f00 = s[0] == 0x5f00;
    let is_ula = (s[0] & 0xfe00) == 0xfc00;
    let is_link_local = (s[0] & 0xffc0) == 0xfe80;
    let is_doc = s[0] == 0x2001 && s[1] == 0x0db8;
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || is_v4_compat
        || is_v4_translated
        || is_discard
        || is_nat64
        || is_6to4
        || is_teredo
        || is_reserved_3fff
        || is_srv6_5f00
        || is_ula
        || is_link_local
        || is_doc)
}
