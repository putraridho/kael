//! Pictures in an answer that live on the web. They are never fetched by themselves: the answer
//! shows the address with a button, and only that press fetches it, so a model can't make the
//! computer call an address (and give away where it is) just by writing it. Even then only a
//! public `http(s)` address is fetched: never this computer, the local network or other
//! addresses that aren't on the open internet, checked again after the name is looked up and
//! at every redirect.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// How a picture from the web stands in the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebImage {
    /// Being fetched.
    Loading,
    /// Fetched to this file.
    Loaded(PathBuf),
    /// Couldn't be fetched: why, in plain words.
    Failed(String),
}

/// A web address split into what the checks need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// `https` rather than `http`.
    pub https: bool,
    /// The host in lower case, without brackets around an IPv6 one.
    pub host: String,
    /// The port given, else the scheme's own.
    pub port: u16,
}

/// Why an address won't be fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Not an `http://` or `https://` address, or not a well-formed one.
    NotWeb,
    /// This computer, the local network, or another address not on the open internet.
    NotPublic,
}

impl Refused {
    /// The reason in plain words.
    pub fn words(&self) -> &'static str {
        match self {
            Refused::NotWeb => "Turnout only loads pictures from web addresses.",
            Refused::NotPublic => {
                "This address is on this computer or a private network, so Turnout won't load it."
            }
        }
    }
}

/// Whether `src` names a picture on the web (`http://` or `https://`), as opposed to a file on
/// this computer.
pub fn is_web(src: &str) -> bool {
    scheme(src).is_some()
}

/// Whether `url` is `https` (or `http`), and what follows the `://`; case doesn't matter.
fn scheme(url: &str) -> Option<(bool, &str)> {
    let starts = |prefix: &str| {
        url.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    if starts("https://") {
        Some((true, &url[8..]))
    } else if starts("http://") {
        Some((false, &url[7..]))
    } else {
        None
    }
}

/// Reads `url` as a web address Turnout may fetch from: `http` or `https`, no user name or
/// password in it, and a host that isn't plainly local. A host given by name is checked again
/// once it is looked up ([`public_addrs`]).
pub fn address(url: &str) -> Result<Address, Refused> {
    let (https, rest) = scheme(url).ok_or(Refused::NotWeb)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') || authority.contains(char::is_whitespace) {
        return Err(Refused::NotWeb);
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (host, after) = v6.split_once(']').ok_or(Refused::NotWeb)?;
        (host, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = match port {
        None => {
            if https {
                443
            } else {
                80
            }
        }
        Some(p) => p.parse::<u16>().map_err(|_| Refused::NotWeb)?,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
    {
        return Err(Refused::NotWeb);
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public(ip) {
            return Err(Refused::NotPublic);
        }
    } else if host.contains(':') {
        return Err(Refused::NotWeb);
    } else if host == "localhost"
        || [".localhost", ".local", ".internal", ".lan", ".home.arpa"]
            .iter()
            .any(|end| host.ends_with(end))
        || !host.contains('.')
    {
        // Names that only mean something on this computer or the local network.
        return Err(Refused::NotPublic);
    }
    Ok(Address { https, host, port })
}

/// Whether `ip` is an address on the open internet: not this computer, not a private or
/// shared network, not link-local (where cloud machines answer questions about themselves),
/// and not one kept for documentation, testing, multicast or later use.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        // Shared address space (carrier-grade NAT).
        || (a == 100 && (64..128).contains(&b))
        // IETF protocol assignments.
        || (a == 192 && b == 0 && c == 0)
        // Benchmarking.
        || (a == 198 && (b == 18 || b == 19))
        // Reserved for later use.
        || a >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = embedded_v4(ip) {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        // Unique local fc00::/7.
        || (s[0] & 0xfe00) == 0xfc00
        // Link-local fe80::/10 and the old site-local fec0::/10.
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        // Documentation 2001:db8::/32.
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        // Teredo 2001::/32, whose real end can't be checked.
        || (s[0] == 0x2001 && s[1] == 0)
        // Discard-only 100::/64.
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0))
}

/// The IPv4 address inside an IPv6 one that carries one: mapped (`::ffff:a.b.c.d`), the old
/// compatible form (`::a.b.c.d`), NAT64 (`64:ff9b::a.b.c.d`) or 6to4 (`2002:aabb:ccdd::`).
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let s = ip.segments();
    let low =
        |hi: u16, lo: u16| Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    if s[..6].iter().all(|x| *x == 0) && !ip.is_unspecified() && !ip.is_loopback() {
        return Some(low(s[6], s[7]));
    }
    if s[0] == 0x0064 && s[1] == 0xff9b && s[2..6].iter().all(|x| *x == 0) {
        return Some(low(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        return Some(low(s[1], s[2]));
    }
    None
}

/// The addresses `address` looks up to, as long as every one of them is public: a name that
/// leads to this computer or the local network even once is refused.
pub fn public_addrs(address: &Address) -> Result<Vec<SocketAddr>, String> {
    let found: Vec<SocketAddr> = (address.host.as_str(), address.port)
        .to_socket_addrs()
        .map_err(|_| format!("Couldn't find {}.", address.host))?
        .collect();
    if found.is_empty() {
        return Err(format!("Couldn't find {}.", address.host));
    }
    if found.iter().any(|a| !is_public(a.ip())) {
        return Err(Refused::NotPublic.words().to_owned());
    }
    Ok(found)
}

/// Redirects followed before giving up.
const REDIRECTS: usize = 4;
/// The biggest picture fetched.
const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// Fetches the picture at `url` into a file of Turnout's own. Blocks: call it off the UI
/// thread. Every hop is checked first and then fetched from the address that was checked, so
/// the name can't lead somewhere else between the check and the fetch.
pub fn fetch(url: &str) -> Result<PathBuf, String> {
    let dir = image_dir().ok_or("Couldn't make a folder for pictures.")?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let out = dir.join(format!("{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut url = url.to_owned();
    for _ in 0..=REDIRECTS {
        let target = address(&url).map_err(|r| r.words().to_owned())?;
        let addrs = public_addrs(&target)?;
        let pinned = match addrs[0].ip() {
            IpAddr::V4(ip) => ip.to_string(),
            IpAddr::V6(ip) => format!("[{ip}]"),
        };
        let done = std::process::Command::new("curl")
            // -q first: no curlrc. No proxy, so the address checked is the one reached.
            .args(["-q", "-sS", "--noproxy", "*", "--proto", "=http,https"])
            .args(["--max-time", "15", "--max-filesize", &MAX_BYTES.to_string()])
            .args(["-A", "Turnout", "-w", "%{http_code} %{redirect_url}", "-o"])
            .arg(&out)
            .arg("--resolve")
            .arg(format!("{}:{}:{pinned}", target.host, target.port))
            .arg(&url)
            .output()
            .map_err(|_| "Couldn't run curl to fetch it.".to_owned())?;
        let said = String::from_utf8_lossy(&done.stdout);
        let (code, next) = said.split_once(' ').unwrap_or((said.as_ref(), ""));
        let code: u16 = code.trim().parse().unwrap_or(0);
        match code {
            200 if done.status.success() && size(&out) > 0 => return Ok(out),
            200 => {
                let _ = std::fs::remove_file(&out);
                return Err(format!("Couldn't fetch the picture from {}.", target.host));
            }
            301 | 302 | 303 | 307 | 308 if !next.trim().is_empty() => {
                url = next.trim().to_owned();
            }
            0 => {
                let _ = std::fs::remove_file(&out);
                return Err(format!("Couldn't reach {}.", target.host));
            }
            other => {
                let _ = std::fs::remove_file(&out);
                return Err(format!("{} answered {other}.", target.host));
            }
        }
    }
    let _ = std::fs::remove_file(&out);
    Err("It sent Turnout on too many redirects.".to_owned())
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// A folder only this run of Turnout made, readable only by this user, for fetched pictures.
/// A folder already there (another user's, say) is never used.
fn image_dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("turnout-pictures-{}-{stamp:x}", std::process::id()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir).ok().map(|()| dir)
    })
    .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_are_read() {
        assert!(is_web("HTTPS://example.com/a.png") && is_web("http://a"));
        assert!(!is_web("pic.png") && !is_web("/tmp/a.png") && !is_web("http:/x"));
        let a = address("https://Example.com/a.png?x=1").ok();
        assert_eq!(
            a,
            Some(Address {
                https: true,
                host: "example.com".into(),
                port: 443
            })
        );
        assert_eq!(
            address("http://example.com:8080/a.png").map(|a| a.port),
            Ok(8080)
        );
        for bad in [
            "file:///etc/passwd",
            "ftp://example.com/a.png",
            "gopher://example.com/",
            "/home/me/a.png",
            "data:image/png;base64,AAAA",
            "https://",
            "https://user:pw@example.com/a.png",
            "https://example.com@evil.com/a.png",
            "http://example.com:99999/a.png",
            "http://exa mple.com/a.png",
            "http://[::1/a.png",
        ] {
            assert_eq!(address(bad), Err(Refused::NotWeb), "{bad}");
        }
    }

    #[test]
    fn local_and_private_addresses_are_refused() {
        for bad in [
            "http://127.0.0.1:9/secret.png",
            "http://127.1.2.3/a.png",
            "http://0.0.0.0/a.png",
            "http://10.0.0.5/a.png",
            "http://172.16.3.4/a.png",
            "http://192.168.1.1/a.png",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/a.png",
            "http://255.255.255.255/a.png",
            "http://224.0.0.1/a.png",
            "http://192.0.2.1/a.png",
            "http://[::1]/a.png",
            "http://[::]/a.png",
            "http://[fe80::1]/a.png",
            "http://[fd00::1]/a.png",
            "http://[::ffff:127.0.0.1]/a.png",
            "http://[::ffff:169.254.169.254]/a.png",
            "http://[64:ff9b::a9fe:a9fe]/a.png",
            "http://[2002:c0a8:0101::1]/a.png",
            "http://localhost/a.png",
            "http://LOCALHOST:3000/a.png",
            "http://printer.local/a.png",
            "http://metadata.google.internal/a.png",
            "http://router/a.png",
            "http://app.localhost./a.png",
        ] {
            assert_eq!(address(bad), Err(Refused::NotPublic), "{bad}");
        }
    }

    #[test]
    fn public_addresses_pass() {
        for good in [
            "https://example.com/a.png",
            "http://93.184.215.14/a.png",
            "https://[2606:4700::6810:84e5]/a.png",
            "https://8.8.8.8/",
        ] {
            assert!(address(good).is_ok(), "{good}");
        }
        assert!(is_public(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        assert!(!is_public(IpAddr::V4(Ipv4Addr::new(169, 254, 0, 1))));
    }

    #[test]
    fn a_name_that_looks_up_to_this_computer_is_refused() {
        // Numbers written oddly are read by the system's lookup as 127.0.0.1.
        let odd = Address {
            https: false,
            host: "127.1".into(),
            port: 80,
        };
        assert_eq!(
            public_addrs(&odd),
            Err(Refused::NotPublic.words().to_owned())
        );
        let looped = Address {
            https: false,
            host: "2130706433".into(),
            port: 80,
        };
        assert!(public_addrs(&looped).is_err());
    }

    #[test]
    fn fetching_never_reaches_a_refused_address() {
        assert_eq!(
            fetch("http://127.0.0.1:9/secret.png"),
            Err(Refused::NotPublic.words().to_owned())
        );
        assert_eq!(
            fetch("file:///etc/passwd"),
            Err(Refused::NotWeb.words().to_owned())
        );
    }
}
