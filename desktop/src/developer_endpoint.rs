//! Validation and address policy for explicitly configured Developer webhooks.
//! No resolver, connection, credential, timer or worker is created here.
use std::{fmt, net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr}};
use url::{Host, Url};

const MAX_URL: usize = 1024;
pub(crate) const MAX_RESOLVED_ADDRESSES: usize = 16;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Refusal { Syntax, Credentials, Scheme, Port, Address, Resolution }

#[derive(Clone, Copy, Eq, PartialEq)]
enum Route { Loopback(SocketAddr), PublicLiteral(SocketAddr), PublicDns }

#[derive(Clone, Eq, PartialEq)]
pub struct Endpoint {
    url: Url,
    route: Route,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Even a normal webhook path can contain an authorization token.
        out.write_str("Endpoint([redacted])")
    }
}

impl Endpoint {
    pub fn parse(text: &str, allow_loopback: bool) -> Result<Self, Refusal> {
        if text.is_empty() || text.len() > MAX_URL || !text.bytes().all(|b| b.is_ascii_graphic()) || text.contains('\\') {
            return Err(Refusal::Syntax);
        }
        let (given_scheme, rest) = text.split_once("://").ok_or(Refusal::Scheme)?;
        if !matches!(given_scheme, "http" | "https") { return Err(Refusal::Scheme); }
        let authority = rest.split_once('/').map_or(rest, |(name, _)| name);
        if authority.contains('@') || text.contains('#') || text.contains('?') { return Err(Refusal::Credentials); }
        let url = Url::parse(text).map_err(|_| Refusal::Syntax)?;
        if url.scheme() != given_scheme || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() || url.query().is_some() {
            return Err(Refusal::Credentials);
        }
        // Never let a normalizing parser turn an ambiguous authority, an encoded
        // consent-breaking path or dot segments into a different request target.
        if url.as_str() != text { return Err(Refusal::Syntax); }
        if url.path().as_bytes().windows(3).any(|w| {
            w[0] == b'%' && matches!((w[1].to_ascii_lowercase(), w[2].to_ascii_lowercase()), (b'0', b'0' | b'a' | b'd'))
        }) { return Err(Refusal::Syntax); }
        let port = url.port_or_known_default().filter(|p| *p != 0).ok_or(Refusal::Port)?;
        let addr = match url.host().ok_or(Refusal::Address)? {
            Host::Ipv4(ip) => Some(ip.into()),
            Host::Ipv6(ip) => Some(ip.into()),
            Host::Domain(name) => {
                if url.scheme() != "https" || !public_dns_name(name) { return Err(Refusal::Address); }
                None
            }
        };
        let route = match addr {
            Some(IpAddr::V4(ip)) if ip == Ipv4Addr::LOCALHOST && allow_loopback && url.scheme() == "http" => Route::Loopback(SocketAddr::new(ip.into(), port)),
            Some(IpAddr::V6(ip)) if ip == Ipv6Addr::LOCALHOST && allow_loopback && url.scheme() == "http" => Route::Loopback(SocketAddr::new(ip.into(), port)),
            Some(ip) if url.scheme() == "https" && public_address(ip) => Route::PublicLiteral(SocketAddr::new(ip, port)),
            Some(_) => return Err(Refusal::Address),
            None => Route::PublicDns,
        };
        Ok(Self { url, route })
    }

    // The sending adapter must use precisely these validated socket addresses
    // for its connection. Passing only the original hostname to a second DNS
    // resolver would drop this check and allow address changes after validation.
    pub fn validate_resolution(&self, resolved: &[SocketAddr]) -> Result<(), Refusal> {
        if resolved.is_empty() || resolved.len() > MAX_RESOLVED_ADDRESSES { return Err(Refusal::Resolution); }
        match self.route {
            Route::Loopback(required) | Route::PublicLiteral(required) if !resolved.iter().all(|a| *a == required) => Err(Refusal::Resolution),
            Route::PublicDns if !resolved.iter().all(|a| {
                Some(a.port()) == self.url.port_or_known_default()
                    && public_address(a.ip())
                    && (match a { SocketAddr::V4(_) => true, SocketAddr::V6(v) => v.scope_id() == 0 })
            }) => Err(Refusal::Resolution),
            _ => Ok(()),
        }
    }

    pub fn request_url(&self) -> &Url { &self.url }
}

fn public_dns_name(name: &str) -> bool {
    let Some((_, scope)) = name.rsplit_once('.') else { return false; };
    !matches!(scope, "localhost" | "local" | "lan" | "internal" | "invalid" | "test" | "example" | "onion")
        && !name.ends_with(".home.arpa")
        && !name.ends_with('.')
        && name.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn public_address(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(ip) => match ip.octets() {
            [0 | 10 | 127, ..] | [169, 254, ..] | [172, 16..=31, ..] | [192, 168, ..]
            | [168, 63, 129, 16] | [100, 64..=127, ..] | [192, 0, 0 | 2, _] | [192, 88, 99, _]
            | [198, 18 | 19, ..] | [198, 51, 100, _] | [203, 0, 113, _] | [224..=255, ..] => false,
            _ => true,
        },
        IpAddr::V6(ip) => match ip.segments() {
            // Global unicast only. Reject transition, documentation and
            // special protocol ranges that can hide or reinterpret an IPv4 target.
            [0x2001, 0..=0x01ff | 0x0db8, ..] | [0x2002, ..] | [0x3fff, ..] => false,
            [first, ..] => (first & 0xe000) == 0x2000,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destination(s: &str) -> SocketAddr { s.parse().unwrap() }

    #[test]
    fn no_credential_uri_or_plaintext_off_host() {
        for bad in [
            " https://example.net/hook", "https://user@example.net/hook", "https://@example.net/hook",
            "https://example.net/hook?token=x", "https://example.net/hook#secret", "file:///tmp/hooks",
            "http://example.net/hook", "https://example.net:0/hook", "https://example.net/path/../hook",
            "https://example.net/hook%0a", "https://example.net/hook%0D", "https://example.net/hook%00",
            "https://localhost/hook", "https://a.localhost/hook", "https://host.home.arpa/hook",
            "https://signon/hook", "https://example.net./hook", "https://example.net\\hook",
        ] { assert!(Endpoint::parse(bad, true).is_err(), "ambiguous or unsafe input admitted: {bad}"); }
        let safe = Endpoint::parse("https://example.net/hook/private-path", false).unwrap();
        assert_eq!(safe.request_url().path(), "/hook/private-path");
        assert_eq!(format!("{safe:?}"), "Endpoint([redacted])");
    }

    #[test]
    fn explicit_literal_loopback_only() {
        let url = "http://127.0.0.1:8123/api/webhook/private-id";
        assert!(Endpoint::parse(url, false).is_err());
        let local = Endpoint::parse(url, true).unwrap();
        assert!(local.validate_resolution(&[destination("127.0.0.1:8123")]).is_ok());
        assert!(local.validate_resolution(&[destination("127.0.0.1:80")]).is_err());
        assert!(local.validate_resolution(&[destination("127.0.0.2:8123")]).is_err());
        let local6 = Endpoint::parse("http://[::1]:8123/hook", true).unwrap();
        assert!(local6.validate_resolution(&[destination("[::1]:8123")]).is_ok());
        for bad in ["http://127.1:8123/hook", "http://localhost:8123/hook", "http://2130706433:8123/hook", "http://127.0.0.2:8123/hook", "http://192.168.1.1/hook", "https://127.0.0.1:8123/hook", "https://[::1]:8123/hook"] {
            assert!(Endpoint::parse(bad, true).is_err(), "noncanonical loopback or off-host HTTP admitted: {bad}");
        }
    }

    #[test]
    fn resolution_is_bounded_and_rejects_rebind_and_mixed_addresses() {
        let remote = Endpoint::parse("https://example.net/hook", false).unwrap();
        let safe = destination("8.8.8.8:443");
        assert!(remote.validate_resolution(&[safe, destination("[2606:4700:4700::1111]:443")]).is_ok());
        assert!(remote.validate_resolution(&[]).is_err());
        assert!(remote.validate_resolution(&[safe; 17]).is_err());
        for address in ["127.0.0.1:443", "169.254.169.254:443", "192.168.1.1:443", "100.100.100.200:443", "192.0.2.1:443", "8.8.8.8:444", "[fe80::1]:443", "[::ffff:7f00:1]:443", "[2002:7f00:1::]:443", "[2001:db8::1]:443"] {
            assert!(remote.validate_resolution(&[safe, destination(address)]).is_err(), "unauthorized address accepted: {address}");
        }
        let literal = Endpoint::parse("https://8.8.8.8/hook", false).unwrap();
        assert!(literal.validate_resolution(&[safe]).is_ok());
        assert!(literal.validate_resolution(&[destination("8.8.4.4:443")]).is_err());
    }
}
