//! User-approved, bounded GET requests. DNS is checked before every request and pinned.
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde::Serialize;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc;
use std::time::Duration;
use url::{Host, Url};

const MAX_URL_BYTES: usize = 2048;
const MAX_BODY_BYTES: usize = 128 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize)]
pub struct FetchResult {
    pub url: String,
    pub status: u16,
    pub content_type: String,
    pub body: String,
    pub truncated: bool,
}

fn parse_url(input: &str) -> Result<Url, String> {
    if input.len() > MAX_URL_BYTES || input.is_empty() {
        return Err("Invalid URL length.".into());
    }
    // The URL parser normalizes away an empty userinfo component (`http://@host`).
    // Inspect the original authority too, before that information is lost.
    let authority = input.split_once(':').map(|(_, rest)| rest)
        .unwrap_or("").trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err("URL credentials are not allowed.".into());
    }
    let url = Url::parse(input).map_err(|_| "Invalid URL.")?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none()
        || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some()
    {
        return Err("Only HTTP(S) URLs without credentials or fragments are allowed.".into());
    }
    // URL parsing normalizes domain names and IP literals before this check.
    if let Some(Host::Domain(host)) = url.host() {
        let host = host.trim_end_matches('.');
        if host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost") {
            return Err("Local hosts are not allowed.".into());
        }
    }
    Ok(url)
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0 || a == 10 || a == 127 || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 0 && c == 2)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Accept only global unicast, excluding special-purpose assignments, documentation,
    // and transition mechanisms that can embed an otherwise forbidden IPv4 address.
    (s[0] & 0xe000) == 0x2000
        && !(s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8))
        && s[0] != 0x2002
        && !(s[0] == 0x3fff && (s[1] & 0xf000) == 0)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn validate_addresses(addresses: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, String> {
    // Reject the entire answer rather than selecting a public address from a mixed answer.
    if addresses.is_empty() || addresses.len() > 64 || addresses.iter().any(|a| !public_ip(a.ip())) {
        return Err("Host did not resolve exclusively to public addresses.".into());
    }
    Ok(addresses)
}

fn resolve(url: &Url) -> Result<Vec<SocketAddr>, String> {
    let port = url.port_or_known_default().ok_or("URL has no port.")?;
    match url.host().ok_or("URL has no host.")? {
        Host::Ipv4(ip) => validate_addresses(vec![SocketAddr::new(ip.into(), port)]),
        Host::Ipv6(ip) => validate_addresses(vec![SocketAddr::new(ip.into(), port)]),
        Host::Domain(host) => {
            let host = host.to_owned();
            let (sender, receiver) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let result = (host.as_str(), port).to_socket_addrs().map(|a| a.collect::<Vec<_>>());
                let _ = sender.send(result);
            });
            let addresses = receiver.recv_timeout(DNS_TIMEOUT)
                .map_err(|_| "DNS resolution timed out.")?
                .map_err(|_| "DNS resolution failed.")?;
            validate_addresses(addresses)
        }
    }
}

fn request(url: &Url, addresses: &[SocketAddr]) -> Result<FetchResult, String> {
    let host = url.host_str().ok_or("URL has no host.")?;
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(TIMEOUT)
        .timeout(TIMEOUT)
        .resolve_to_addrs(host, addresses)
        .build().map_err(|_| "Could not initialize web request.")?;
    let mut response = client.get(url.clone()).send().map_err(|_| "Web request failed.")?;
    let status = response.status();
    if status.is_redirection() {
        return Err("Redirects are not allowed.".into());
    }
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let media_type = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if !(media_type.starts_with("text/") || media_type == "application/json" || media_type.ends_with("+json")) {
        return Err("Only text and JSON responses are supported.".into());
    }
    let mut bytes = Vec::new();
    response.by_ref().take((MAX_BODY_BYTES + 1) as u64).read_to_end(&mut bytes)
        .map_err(|_| "Could not read web response.")?;
    let truncated = bytes.len() > MAX_BODY_BYTES;
    bytes.truncate(MAX_BODY_BYTES);
    Ok(FetchResult {
        url: url.as_str().to_owned(),
        status: status.as_u16(),
        content_type,
        body: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}

/// Validate a requested URL without resolving DNS or making a network request.
pub fn validate_url(input: &str) -> Result<(), String> {
    let url = parse_url(input)?;
    match url.host() {
        Some(Host::Ipv4(ip)) if !public_v4(ip) => Err("Only public addresses are allowed.".into()),
        Some(Host::Ipv6(ip)) if !public_v6(ip) => Err("Only public addresses are allowed.".into()),
        _ => Ok(()),
    }
}

/// Fetch a URL only after the caller has obtained explicit user approval.
/// This function blocks and must be called outside an async executor thread.
pub fn get(input: &str) -> Result<FetchResult, String> {
    let url = parse_url(input)?;
    let addresses = resolve(&url)?;
    request(&url, &addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn addr(s: &str) -> SocketAddr { s.parse().unwrap() }

    #[test]
    fn rejects_unsafe_urls_and_addresses() {
        for url in ["http://localhost/", "http://x.localhost/", "file:///etc/passwd", "http://u:p@example.com/", "http://@example.com/", "http://example.com/#x", "http:///", "http://example.com/#", &format!("http://example.com/{}", "x".repeat(MAX_URL_BYTES))] {
            assert!(parse_url(url).is_err(), "{url}");
        }
        for ip in ["127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.1", "169.254.1.1", "100.64.0.1", "224.0.0.1", "240.0.0.1", "192.0.2.1", "::1", "::", "fc00::1", "fe80::1", "ff02::1", "::ffff:8.8.8.8", "2001:db8::1", "2002:0808:0808::1"] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        assert!(public_ip("8.8.8.8".parse().unwrap()));
        assert!(public_ip("2606:4700:4700::1111".parse().unwrap()));
        assert!(validate_addresses(vec![addr("8.8.8.8:80"), addr("127.0.0.1:80")]).is_err());
        assert!(validate_addresses(vec![addr("[2606:4700:4700::1111]:80"), addr("[::1]:80")]).is_err());
        assert!(resolve(&parse_url("http://127.0.0.1/").unwrap()).is_err());
        assert!(resolve(&parse_url("http://[::1]/").unwrap()).is_err());
        assert!(resolve(&parse_url("http://[::ffff:8.8.8.8]/").unwrap()).is_err());
        assert!(validate_url("http://127.0.0.1/").is_err());
        assert!(validate_url("http://[::1]/").is_err());
        assert!(validate_url("file:///etc/passwd").is_err());
        assert!(validate_url("https://example.com/").is_ok());
        assert!(validate_addresses(vec![addr("8.8.8.8:80")]).is_ok());
    }

    // Test-only injection bypasses DNS, so the local mock can exercise the same
    // request code. Production get() always validates the entire DNS answer.
    fn mock(response: Vec<u8>) -> Result<FetchResult, String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(&response);
        });
        let url = Url::parse(&format!("http://example.test:{}/", address.port())).unwrap();
        let result = request(&url, &[address]);
        server.join().unwrap();
        result
    }

    #[test]
    fn handles_text_redirect_and_bounded_body() {
        let result = mock(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec()).unwrap();
        assert_eq!(result.body, "hello");
        assert_eq!(result.status, 200);
        assert!(!result.truncated);
        assert!(mock(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/\r\nContent-Length: 0\r\n\r\n".to_vec()).is_err());
        let mut response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n".to_vec();
        response.extend(vec![b'x'; MAX_BODY_BYTES + 100]);
        let result = mock(response).unwrap();
        assert!(result.truncated);
        assert_eq!(result.body.len(), MAX_BODY_BYTES);
    }
}
