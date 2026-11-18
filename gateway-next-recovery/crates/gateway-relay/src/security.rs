use crate::RelayError;
use gateway_domain::Source;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use url::{Host, Url};

const DNS_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DNS_ADDRESSES: usize = 64;
type DnsError = Box<dyn std::error::Error + Send + Sync>;

fn invalid_url() -> RelayError {
    RelayError::new("invalid_source_url", 400, false)
}

fn address_blocked() -> RelayError {
    RelayError::new("source_address_blocked", 400, false)
}

pub(crate) fn base_url(raw: &str, allow_private: bool) -> Result<Url, RelayError> {
    if raw.len() > 4096
        || raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(invalid_url());
    }
    // URL parsers canonicalize empty userinfo away. Check the raw authority too,
    // so https://@host and https://:@host cannot evade the credentials ban.
    let authority = raw
        .split_once("://")
        .ok_or_else(invalid_url)?
        .1
        .split(['/', '?', '#'])
        .next()
        .ok_or_else(invalid_url)?;
    if authority.is_empty() || authority.contains('@') {
        return Err(invalid_url());
    }
    let url = Url::parse(raw).map_err(|_| invalid_url())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port_or_known_default().is_none_or(|port| port == 0)
    {
        return Err(invalid_url());
    }
    match url.host().ok_or_else(invalid_url)? {
        Host::Ipv4(ip) => validate_ip(IpAddr::V4(ip), allow_private)?,
        Host::Ipv6(ip) => validate_ip(IpAddr::V6(ip), allow_private)?,
        Host::Domain(name) => validate_name(name, allow_private)?,
    }
    Ok(url)
}

/// Appends a plugin-declared relative path to the source base URL.
///
/// Only the path varies: scheme, host and port always come from the source's own
/// `base_url`, so a manifest cannot move a stored credential to another host.
/// The path was already validated by the plugin contract, but it is re-checked
/// here because this is the last point before the request goes out.
pub(crate) fn endpoint_with_path(source: &Source, relative: &str) -> Result<Url, RelayError> {
    let base = base_url(&source.base_url, source.allow_private)?;
    // Do not trim: a path with surrounding whitespace is a manifest bug, and
    // silently normalizing it would hide that from whoever wrote the manifest.
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.contains("://")
        || relative.contains('?')
        || relative.contains('#')
        || relative.contains('\\')
        || relative
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        || relative
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
    {
        return Err(invalid_url());
    }
    // Deliberately append rather than Url::join: joining an absolute path would
    // erase a configured /v1 or vendor API prefix.
    Url::parse(&format!(
        "{}/{relative}",
        base.as_str().trim_end_matches('/')
    ))
    .map_err(|_| invalid_url())
}

fn validate_name(name: &str, allow_private: bool) -> Result<(), RelayError> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return Err(invalid_url());
    }
    for blocked in [
        "metadata",
        "metadata.google.internal",
        "metadata.goog",
        "metadata.azure.internal",
        "metadata.aws.internal",
        "instance-data",
        "instance-data.ec2.internal",
        "metadata.oraclecloud.com",
        "metadata.tencentyun.com",
    ] {
        if name == blocked || name.ends_with(&format!(".{blocked}")) {
            return Err(address_blocked());
        }
    }
    if !allow_private && (name == "localhost" || name.ends_with(".localhost")) {
        return Err(address_blocked());
    }
    Ok(())
}

fn ipv4_in(ip: Ipv4Addr, network: [u8; 4], prefix: u32) -> bool {
    let mask = u32::MAX << (32 - prefix);
    u32::from(ip) & mask == u32::from(Ipv4Addr::from(network)) & mask
}

fn validate_ipv4(ip: Ipv4Addr, allow_private: bool) -> Result<(), RelayError> {
    // Link-local, metadata/virtual control-plane endpoints, multicast,
    // unspecified and reserved/non-routable ranges are NEVER opted into.
    let forbidden = [
        ([0, 0, 0, 0], 8),
        ([169, 254, 0, 0], 16),
        ([224, 0, 0, 0], 4),
        ([240, 0, 0, 0], 4),
        ([192, 0, 0, 0], 24),
        ([192, 0, 2, 0], 24),
        ([192, 88, 99, 0], 24),
        ([198, 18, 0, 0], 15),
        ([198, 51, 100, 0], 24),
        ([203, 0, 113, 0], 24),
    ];
    if forbidden
        .iter()
        .any(|(network, prefix)| ipv4_in(ip, *network, *prefix))
        || ip == Ipv4Addr::new(100, 100, 100, 200)
        || ip == Ipv4Addr::new(168, 63, 129, 16)
    {
        return Err(address_blocked());
    }
    let private = ip.is_private() || ip.is_loopback() || ipv4_in(ip, [100, 64, 0, 0], 10);
    if private && !allow_private {
        return Err(address_blocked());
    }
    Ok(())
}

fn validate_ipv6(ip: Ipv6Addr, allow_private: bool) -> Result<(), RelayError> {
    // Mapped literals must obey the same policy as their actual IPv4 target.
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return validate_ipv4(mapped, allow_private);
    }
    let segments = ip.segments();
    if ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254) {
        return Err(address_blocked());
    }
    if ip.is_loopback() || segments[0] & 0xfe00 == 0xfc00 {
        return if allow_private {
            Ok(())
        } else {
            Err(address_blocked())
        };
    }
    // Permit native global unicast only. This also excludes link-local,
    // multicast, unspecified, IPv4-compatible, NAT64 and deprecated site-local
    // encodings. Block 6to4/Teredo and documentation/special-purpose ranges:
    // their embedded IPv4 addresses must not bypass the IPv4 policy.
    if segments[0] & 0xe000 != 0x2000
        || segments[0] == 0x2002
        || (segments[0] == 0x2001 && segments[1] < 0x0200)
        || (segments[0] == 0x2001 && segments[1] == 0x0db8)
        || (segments[0] == 0x3fff && segments[1] & 0xf000 == 0)
    {
        return Err(address_blocked());
    }
    Ok(())
}

fn validate_ip(ip: IpAddr, allow_private: bool) -> Result<(), RelayError> {
    match ip {
        IpAddr::V4(ip) => validate_ipv4(ip, allow_private),
        IpAddr::V6(ip) => validate_ipv6(ip, allow_private),
    }
}

struct SystemResolver;

impl Resolve for SystemResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = tokio::net::lookup_host((name.as_str(), 0))
                .await
                .map_err(|_| {
                    Box::new(RelayError::new("source_dns_failed", 502, true)) as DnsError
                })?;
            let owned: Vec<_> = addrs.take(MAX_DNS_ADDRESSES + 1).collect();
            Ok(Box::new(owned.into_iter()) as Addrs)
        })
    }
}

/// Resolve a host to addresses that have passed the same checks the HTTP client
/// applies, for callers that open their own socket.
///
/// A WebSocket handshake builds its own TCP stream, which means it does not go
/// through reqwest's resolver. Left alone, that is a hole straight through the
/// SSRF guard: the HTTP hops of the same adapter are checked and the socket that
/// follows is not. Rather than re-implement the rules at that call site, this
/// exposes the one resolver that already implements them — name validation,
/// timeout, every-address validation (so a mixed public/private answer fails
/// closed), and an address-count bound.
pub(crate) async fn resolve_guarded(
    host: &str,
    port: u16,
    allow_private: bool,
) -> Result<Vec<SocketAddr>, RelayError> {
    use reqwest::dns::Resolve as _;
    use std::str::FromStr as _;
    let name = match Name::from_str(host) {
        Ok(name) => name,
        Err(_) => return Err(invalid_url()),
    };
    let resolver = GuardedResolver::new(allow_private);
    // The resolver's error is a boxed trait object that already *is* a RelayError.
    // Downcast instead of wrapping, so the caller sees the same stable code it
    // would see on the HTTP path (`source_private_address`, `source_dns_failed`, …)
    // rather than a generic transport failure.
    let resolved = match resolver.resolve(name).await {
        Ok(resolved) => resolved,
        Err(error) => {
            return Err(match error.downcast::<RelayError>() {
                Ok(error) => *error,
                Err(_) => RelayError::new("source_dns_failed", 502, true),
            });
        }
    };
    let mut out = Vec::new();
    for addr in resolved {
        out.push(SocketAddr::new(addr.ip(), port));
    }
    if out.is_empty() {
        return Err(RelayError::new("source_dns_failed", 502, true));
    }
    Ok(out)
}

pub(crate) struct GuardedResolver {
    allow_private: bool,
    inner: Arc<dyn Resolve>,
}

impl GuardedResolver {
    pub(crate) fn new(allow_private: bool) -> Self {
        Self {
            allow_private,
            inner: Arc::new(SystemResolver),
        }
    }
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_private = self.allow_private;
        let inner = self.inner.clone();
        Box::pin(async move {
            validate_name(name.as_str(), allow_private)
                .map_err(|error| Box::new(error) as DnsError)?;
            let resolved = tokio::time::timeout(DNS_TIMEOUT, inner.resolve(name))
                .await
                .map_err(|_| {
                    Box::new(RelayError::new("source_dns_timeout", 504, true)) as DnsError
                })??;
            let mut addrs: Vec<SocketAddr> = Vec::new();
            // Validate ALL results before handing any to the connector. Mixed
            // public/private answers fail closed, including DNS rebinding. The
            // connector uses these very addresses, not a second DNS lookup.
            for addr in resolved.take(MAX_DNS_ADDRESSES + 1) {
                validate_ip(addr.ip(), allow_private)
                    .map_err(|error| Box::new(error) as DnsError)?;
                addrs.push(addr);
            }
            if addrs.is_empty() || addrs.len() > MAX_DNS_ADDRESSES {
                return Err(Box::new(RelayError::new("source_dns_failed", 502, true)) as DnsError);
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_contracts::SourceInput;
    use gateway_domain::AuthKind;
    use std::{collections::VecDeque, sync::Mutex};

    fn input(base_url: &str, allow_private: bool) -> SourceInput {
        SourceInput {
            name: "test".into(),
            base_url: base_url.into(),
            auth_kind: AuthKind::None,
            plugin_id: None,
            provider_id: None,
            enabled: true,
            allow_private,
            models: vec![],
            secret: None,
            clear_secret: false,
            verification: None,
            adjustments: None,
        }
    }

    #[test]
    fn requires_private_opt_in_and_blocks_special_addresses_even_with_it() {
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.0.1",
            "100.64.1.2",
            "::1",
            "fd12::123",
            "::ffff:127.0.0.1",
        ] {
            let ip = address.parse().unwrap();
            assert!(validate_ip(ip, false).is_err(), "{address}");
            assert!(validate_ip(ip, true).is_ok(), "{address}");
        }
        for address in [
            "0.0.0.0",
            "0.1.2.3",
            "169.254.169.254",
            "169.254.170.2",
            "100.100.100.200",
            "168.63.129.16",
            "224.0.0.1",
            "255.255.255.255",
            "192.0.0.192",
            "192.0.2.1",
            "198.18.0.1",
            "::",
            "fe80::1",
            "ff02::1",
            "fec0::1",
            "fd00:ec2::254",
            "::ffff:169.254.169.254",
            "::ffff:224.0.0.1",
            "::127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2002:a9fe:a9fe::",
            "2001:0::1",
            "2001:db8::1",
            "3fff::1",
        ] {
            let ip = address.parse().unwrap();
            assert!(validate_ip(ip, false).is_err(), "{address}");
            assert!(validate_ip(ip, true).is_err(), "{address}");
        }
        for address in [
            "1.1.1.1",
            "8.8.8.8",
            "172.15.255.255",
            "172.32.0.0",
            "2001:4860:4860::8888",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(
                validate_ip(address.parse().unwrap(), false).is_ok(),
                "{address}"
            );
        }
    }

    #[test]
    fn rejects_url_ambiguity_credentials_and_metadata_names() {
        for raw in [
            "ftp://example.com/v1",
            "file:///etc/passwd",
            "mock://demo/v1",
            "//example.com/v1",
            "https://user:secret@example.com/v1",
            "https://@example.com/v1",
            "https://:@example.com/v1",
            "https://example.com/v1?",
            "https://example.com/v1#",
            "https://example.com/v1?api_key=secret",
            " https://example.com/v1",
            "https://example.com/\nv1",
            "http://example.com\\@127.0.0.1/v1",
            "https:///example.com/v1",
            "http://example.com:0/v1",
            "http://[fe80::1%25eth0]/v1",
            "http://metadata.google.internal/v1",
            "http://METADATA.GOOGLE.INTERNAL./v1",
            "http://instance-data/v1",
            "http://metadata/v1",
        ] {
            assert!(crate::validate_source(&input(raw, true)).is_err(), "{raw}");
        }
    }

    #[test]
    fn canonicalized_numeric_hosts_cannot_bypass_address_checks() {
        for raw in [
            "http://2130706433/v1",
            "http://127.1/v1",
            "http://0x7f000001/v1",
            "http://0177.0.0.1/v1",
            "http://[::ffff:127.0.0.1]/v1",
            "http://localhost/v1",
            "http://LOCALHOST./v1",
        ] {
            assert!(crate::validate_source(&input(raw, false)).is_err(), "{raw}");
            assert!(crate::validate_source(&input(raw, true)).is_ok(), "{raw}");
        }
        for raw in [
            "http://2852039166/v1",
            "http://0xa9fea9fe/v1",
            "http://[::ffff:169.254.169.254]/v1",
        ] {
            assert!(crate::validate_source(&input(raw, true)).is_err(), "{raw}");
        }
    }

    #[test]
    fn preserves_api_prefix_and_omits_duplicate_slashes() {
        for (base, expected) in [
            ("https://example.com/v1", "https://example.com/v1/models"),
            ("https://example.com/v1///", "https://example.com/v1/models"),
            (
                "https://example.com/vendor/api",
                "https://example.com/vendor/api/models",
            ),
            ("https://example.com", "https://example.com/models"),
        ] {
            let source = Source {
                id: "test".into(),
                name: "test".into(),
                base_url: base.into(),
                auth_kind: AuthKind::None,
                plugin_id: "openai-compatible".into(),
                provider_id: None,
                enabled: true,
                allow_private: false,
                is_demo: false,
                models: vec![],
                has_secret: false,
                status: "unknown".into(),
                last_error: None,
                updated_at: 0,
            };
            assert_eq!(
                endpoint_with_path(&source, "models").unwrap().as_str(),
                expected
            );
        }
        // A plugin's declared path is appended, never resolved: the configured
        // prefix survives and the host is always the one the user configured.
        let source = Source {
            id: "test".into(),
            name: "test".into(),
            base_url: "https://vendor.example/api".into(),
            auth_kind: AuthKind::None,
            plugin_id: "openai-compatible".into(),
            provider_id: None,
            enabled: true,
            allow_private: false,
            is_demo: false,
            models: vec![],
            has_secret: false,
            status: "unknown".into(),
            last_error: None,
            updated_at: 0,
        };
        assert_eq!(
            endpoint_with_path(&source, "v1/chat/completions")
                .unwrap()
                .as_str(),
            "https://vendor.example/api/v1/chat/completions"
        );
        for rejected in [
            "",                  // empty
            "/v1/messages",      // absolute path would reset the prefix
            "//evil.example/v1", // protocol-relative
            "https://evil.example/v1",
            "v1/../admin", // dot segment
            "v1/chat?x=1", // query
            "v1/chat#f",   // fragment
            " v1/chat",    // leading space
            "v1\\chat",    // backslash
        ] {
            assert!(
                endpoint_with_path(&source, rejected).is_err(),
                "{rejected:?} must be refused"
            );
        }
    }

    struct Answers(Mutex<VecDeque<Vec<SocketAddr>>>);
    impl Resolve for Answers {
        fn resolve(&self, _: Name) -> Resolving {
            let addresses = self
                .0
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra DNS lookup");
            Box::pin(async move { Ok(Box::new(addresses.into_iter()) as Addrs) })
        }
    }

    fn resolver(allow_private: bool, answers: &[&[&str]]) -> GuardedResolver {
        let answers = answers
            .iter()
            .map(|batch| {
                batch
                    .iter()
                    .map(|ip| SocketAddr::new(ip.parse().unwrap(), 0))
                    .collect()
            })
            .collect();
        GuardedResolver {
            allow_private,
            inner: Arc::new(Answers(Mutex::new(answers))),
        }
    }

    #[tokio::test]
    async fn dns_validates_every_answer_and_rechecks_on_rebinding() {
        let guarded = resolver(false, &[&["8.8.8.8", "1.1.1.1"], &["127.0.0.1"]]);
        let first: Vec<_> = guarded
            .resolve("provider.test".parse().unwrap())
            .await
            .unwrap()
            .collect();
        assert_eq!(first.len(), 2);
        assert!(guarded
            .resolve("provider.test".parse().unwrap())
            .await
            .is_err());
        let mixed = resolver(false, &[&["8.8.8.8", "10.0.0.1"]]);
        assert!(mixed
            .resolve("provider.test".parse().unwrap())
            .await
            .is_err());
        let private = resolver(true, &[&["10.0.0.1"], &["169.254.169.254"]]);
        assert_eq!(
            private
                .resolve("provider.test".parse().unwrap())
                .await
                .unwrap()
                .count(),
            1
        );
        assert!(private
            .resolve("provider.test".parse().unwrap())
            .await
            .is_err());
        let empty = resolver(true, &[&[]]);
        assert!(empty
            .resolve("provider.test".parse().unwrap())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn connector_uses_guarded_addresses_and_never_resolves_twice() {
        // An in-process socket and injected DNS answer prove that the connector
        // uses the vetted address, with the original host retained on the wire.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut received = Vec::new();
            while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                let mut buf = [0u8; 4096];
                let length = socket.read(&mut buf).await.unwrap();
                assert!(length > 0, "client closed before sending headers");
                received.extend_from_slice(&buf[..length]);
                assert!(received.len() <= 16 * 1024);
            }
            let request = std::str::from_utf8(&received).unwrap().to_ascii_lowercase();
            assert!(request.contains(&format!("host: provider.test:{port}")));
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .dns_resolver(Arc::new(resolver(true, &[&["127.0.0.1"]])))
            .build()
            .unwrap();
        assert_eq!(
            client
                .get(format!("http://provider.test:{port}/v1/models"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "ok"
        );
        server.await.unwrap();
        let blocked_client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .dns_resolver(Arc::new(resolver(false, &[&["127.0.0.1"]])))
            .build()
            .unwrap();
        let error = blocked_client
            .get(format!("http://provider.test:{port}/v1/models"))
            .send()
            .await
            .unwrap_err();
        assert_eq!(
            RelayError::from_transport(error).code,
            "source_address_blocked"
        );
    }

    /// `resolve_guarded` is the entry point the WebSocket hop uses. It must not
    /// be a second, weaker path: a private host has to be refused here exactly as
    /// it is for HTTP, or the socket becomes a way around the guard.
    #[tokio::test]
    async fn the_socket_entry_point_applies_the_same_guard_as_http() {
        use reqwest::dns::Resolve as _;
        // A literal private address never reaches DNS, and is refused by the
        // caller before any lookup; here the name path is what matters, so this
        // asserts the resolver used by the socket refuses a private literal too.
        let guarded = resolver(false, &[&["10.0.0.1"]]);
        let resolved = guarded.resolve("provider.test".parse().unwrap()).await;
        assert!(resolved.is_err());

        // And an empty answer is a failure, not an empty success.
        let empty = resolver(false, &[&[]]);
        assert!(empty
            .resolve("provider.test".parse().unwrap())
            .await
            .is_err());
    }
}
