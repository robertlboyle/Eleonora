//! Copy to a Phone.
//!
//! The computer listens on the network (`offer_to_phone`) and shows a QR code holding its
//! address, the port, and a one-time code. The phone reads it (`read_qr` on the camera's
//! picture, or the code typed), asks what's there (`about`), then fetches the backup and restores
//! it as it arrives (`receive` → `backup::restore_stream`): nothing is stored on either side but
//! the library itself (and the database's copy the backup always makes on the computer).
//!
//! A copy that's cut off (the Wi-Fi drops, the phone sleeps, Stop) picks up where it stopped
//! the unfinished folder keeps a mark naming the library
//! it's a copy of (`backup::PARTIAL_MARK`); the next copy of that library goes into it
//! (`destination`), the phone tells the computer which files it has whole, and only the rest
//! comes (`backup.rs` explains which files are safe to keep). The phone tries again by itself for
//! a few minutes after a drop; after that, starting Copy to a Phone again on both goes on.
//!
//! An iPhone on a USB cable needs no network at all: the phone, once it has the code, also
//! listens on `USB_PORT` on itself; the computer looks for iPhones through Apple's USB service
//! every second and opens a connection to that port (`usbmux::connect`), and the phone sends its
//! requests over it as it would over the network. Whichever way reaches the computer first is
//! used, the cable first. Android phones use their USB tethering instead: a network like any
//! other (`phone_cable`), offered first.
//!
//! Plain HTTP on the local network, made safe by the code: the backup is sealed with it as its
//! password (AES-256-GCM, Argon2id: `backup.rs`), so only someone who saw the code can read it,
//! and a change on the way is found; requests must name a token made from it, so nobody else
//! gets even the sealed bytes. The code is 160 random bits and works only while the computer's
//! window shows it. With the backup sealed, the mail servers' passwords go along (as in a backup
//! with a password); Microsoft and Google sign in again on the phone.

use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::backup::{BackupOptions, BackupReport, RestoreReport, Sizes};
use crate::error::{Error, IoContext, Result};
use crate::progress::Progress;
use crate::usbmux::Link;

/// The port tried first (another is taken when it's in use).
pub const PORT: u16 = 47893;
/// How long the computer waits for a phone to connect (or to try again after a drop) before the
/// code stops working. The copy itself has no time limit: a big library (200 GB) takes hours.
const WAIT: Duration = Duration::from_secs(30 * 60);
const PREFIX: &str = "ELEONORA-SYNC/1/";
/// The port Eleonora on an iPhone listens on (on the phone itself) for the computer to reach it
/// over the USB cable through Apple's USB service (`usbmux`).
pub const USB_PORT: u16 = 47894;
static USB_PORT_NOW: AtomicU16 = AtomicU16::new(USB_PORT);
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Where the computer is and the one-time code: what the QR code holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    /// 32 letters and digits (base32 of 20 random bytes).
    pub secret: String,
}

impl Offer {
    /// The QR code's text: `ELEONORA-SYNC/1/<address>+<address>/<port>/<code>` (only capitals,
    /// digits and `/+.`, which a QR code holds compactly).
    pub fn text(&self) -> String {
        let addresses: Vec<String> = self.addresses.iter().map(|a| a.to_string()).collect();
        format!("{PREFIX}{}/{}/{}", addresses.join("+"), self.port, self.secret)
    }

    /// Reads a QR code's text.
    pub fn parse(text: &str) -> Result<Offer> {
        let rest = text.trim().strip_prefix(PREFIX).ok_or_else(|| Error::Other("That isn't an Eleonora code (on the computer: File ▸ Copy to a Phone).".into()))?;
        let mut parts = rest.split('/');
        let (Some(addresses), Some(port), Some(secret), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return Err(Error::Other("That Eleonora code is damaged: show it again on the computer.".into()));
        };
        let addresses: Vec<IpAddr> = addresses.split('+').filter_map(|a| a.parse().ok()).collect();
        let port = port.parse().map_err(|_| Error::Other("That Eleonora code is damaged.".into()))?;
        if addresses.is_empty() {
            return Err(Error::Other("That Eleonora code names no address.".into()));
        }
        Ok(Offer { addresses, port, secret: normal_code(secret)? })
    }

    /// The address and code typed by hand (when the camera can't read the QR code): the address
    /// as the computer shows it ("192.168.1.20:47893", or without the port).
    pub fn typed(address: &str, code: &str) -> Result<Offer> {
        let address = address.trim();
        let (host, port) = match address.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, p.trim().parse().map_err(|_| Error::Other(format!("“{address}” isn't an address like 192.168.1.20:{PORT}.")))?),
            _ => (address, PORT),
        };
        let ip: IpAddr = host.parse().map_err(|_| Error::Other(format!("“{address}” isn't an address like 192.168.1.20:{PORT}.")))?;
        Ok(Offer { addresses: vec![ip], port, secret: normal_code(code)? })
    }

    /// The code as the computer shows it, in groups of four ("ABCD-EFGH-…").
    pub fn shown_code(&self) -> String {
        self.secret.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join("-")
    }

    /// The address to type, the first one the computer offers.
    pub fn shown_address(&self) -> String {
        self.addresses.first().map(|a| format!("{a}:{}", self.port)).unwrap_or_default()
    }

    fn token(&self) -> String {
        let key = blake3::derive_key("Eleonora phone sync 1 request token", self.secret.as_bytes());
        key[..16].iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// A code as typed: spaces and dashes dropped, any case, and the letters a 0, 1 or 8 stand for.
fn normal_code(typed: &str) -> Result<String> {
    let code: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            '0' => 'O',
            '1' => 'I',
            '8' => 'B',
            c => c,
        })
        .collect();
    if code.len() != 32 || !code.bytes().all(|b| ALPHABET.contains(&b)) {
        return Err(Error::Other("That code isn't right: it's 32 letters and digits, as the computer shows it.".into()));
    }
    Ok(code)
}

fn new_secret() -> Result<String> {
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes).map_err(|e| Error::Other(format!("no randomness: {e}")))?;
    // base32: 160 bits = 32 letters of 5 bits
    let mut bits = 0u64;
    let mut have = 0;
    let mut out = String::new();
    for b in bytes {
        bits = (bits << 8) | b as u64;
        have += 8;
        while have >= 5 {
            have -= 5;
            out.push(ALPHABET[((bits >> have) & 31) as usize] as char);
        }
    }
    Ok(out)
}

/// One of this computer's networks a phone can reach it on.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Network {
    pub ip: IpAddr,
    /// What people call it: "Wi-Fi", "USB 10/100/1000 LAN", "Ethernet 2".
    pub name: String,
    /// The system's own name for it ("en7"; on Windows the adapter's description).
    pub device: String,
    /// The one this computer usually sends by.
    pub usual: bool,
    /// A cable straight to the phone with no router (169.254.x.x).
    pub direct: bool,
    /// The phone's own USB tethering (Android) or Personal Hotspot over USB (iPhone): the cable
    /// to the phone, offered first.
    #[serde(default)]
    pub phone: bool,
}

/// The address this computer's usual route goes out by (a UDP "connect" sends nothing).
fn usual_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:53").ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(a) if !a.ip().is_unspecified() && !a.ip().is_loopback() => Some(*a.ip()),
        _ => None,
    }
}

/// Networks only for virtual machines and containers on this computer: no phone is there.
fn virtual_only(device: &str, name: &str) -> bool {
    let d = device.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    ["docker", "veth", "br-", "virbr", "vmnet", "vboxnet", "bridge", "lxc", "lxd", "cni", "flannel", "podman"].iter().any(|p| d.starts_with(p))
        || n.starts_with("vethernet")
        || ["hyper-v", "virtualbox", "vmware", "wsl"].iter().any(|p| n.contains(p) || d.contains(p))
}

/// A network that is a phone sharing its connection over the USB cable: Android's USB tethering
/// ("Remote NDIS based Internet Sharing Device" on Windows, rndis_host on Linux) or an iPhone's
/// Personal Hotspot over USB ("Apple Mobile Device Ethernet", "iPhone USB", ipheth).
fn phone_cable(device: &str, name: &str) -> bool {
    let d = device.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    ["remote ndis", "rndis", "apple mobile device ethernet", "iphone usb", "ipad usb", "ipheth", "usb tethering"].iter().any(|p| d.contains(p) || n.contains(p))
}

/// This computer's networks (IPv4), a phone's USB tethering first, then the usual one, then home and office networks, then
/// cables straight to a phone, then the rest. Each is named as the system names it.
pub fn networks() -> Vec<Network> {
    let usual = usual_address();
    let mut found: Vec<Network> = Vec::new();
    for (device, name, ip) in interfaces() {
        if ip.is_loopback() || ip.is_unspecified() || virtual_only(&device, &name) || found.iter().any(|n| n.ip == IpAddr::V4(ip)) {
            continue;
        }
        let phone = phone_cable(&device, &name);
        found.push(Network { ip: IpAddr::V4(ip), name, device, usual: Some(ip) == usual, direct: ip.is_link_local(), phone });
    }
    // (a system Eleonora can't list: the usual route's address at least)
    if found.is_empty() {
        if let Some(ip) = usual {
            found.push(Network { ip: IpAddr::V4(ip), name: "Network".into(), device: String::new(), usual: true, direct: false, phone: false });
        }
    }
    found.sort_by_key(|n| {
        let private = matches!(n.ip, IpAddr::V4(v) if v.is_private());
        (!n.phone, !n.usual, !private, !n.direct)
    });
    found
}

/// This computer's addresses on its networks, in the order `networks` gives.
pub fn local_addresses() -> Vec<IpAddr> {
    networks().into_iter().map(|n| n.ip).collect()
}

/// (device, name people know it by, address) of every network that's up. Per system: Rust's
/// standard library can't list them (a library such as if-addrs could replace both).
#[cfg(unix)]
fn interfaces() -> Vec<(String, String, Ipv4Addr)> {
    let mut out = Vec::new();
    // SAFETY: getifaddrs' list is read only while held and freed once.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut p = list;
        while !p.is_null() {
            let a = &*p;
            let up = a.ifa_flags as u64 & libc::IFF_UP as u64 != 0 && a.ifa_flags as u64 & libc::IFF_LOOPBACK as u64 == 0;
            if up && !a.ifa_addr.is_null() && (*a.ifa_addr).sa_family as i32 == libc::AF_INET && !a.ifa_name.is_null() {
                let sin = &*(a.ifa_addr as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                let device = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
                out.push((device, String::new(), ip));
            }
            p = a.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    let names = friendly_names();
    out.into_iter()
        .map(|(device, _, ip)| {
            let name = names.iter().find(|(d, _)| *d == device).map(|(_, n)| n.clone()).unwrap_or_else(|| guess_name(&device));
            (device, name, ip)
        })
        .collect()
}

/// The Mac's names for its network ports ("Wi-Fi", "USB 10/100/1000 LAN", "Thunderbolt Ethernet").
#[cfg(target_os = "macos")]
fn friendly_names() -> Vec<(String, String)> {
    let Ok(out) = std::process::Command::new("/usr/sbin/networksetup").arg("-listallhardwareports").output() else { return Vec::new() };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names = Vec::new();
    let mut port = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("Hardware Port: ") {
            port = Some(p.trim().to_string());
        } else if let (Some(d), Some(p)) = (line.strip_prefix("Device: "), port.take()) {
            names.push((d.trim().to_string(), p));
        }
    }
    names
}

#[cfg(all(unix, not(target_os = "macos")))]
fn friendly_names() -> Vec<(String, String)> {
    Vec::new()
}

/// A name from a device's own (Linux: wl… = Wi-Fi, enx… = USB, en… / eth… = Ethernet).
#[cfg(unix)]
fn guess_name(device: &str) -> String {
    let d = device.to_ascii_lowercase();
    let usb = std::fs::read_link(format!("/sys/class/net/{device}/device")).map(|l| l.to_string_lossy().contains("usb")).unwrap_or(false);
    let driver = std::fs::read_link(format!("/sys/class/net/{device}/device/driver")).ok().and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    if driver == "ipheth" {
        "iPhone USB".into()
    } else if driver == "rndis_host" {
        "Phone's USB tethering (rndis)".into()
    } else if d.starts_with("wl") || d.starts_with("wlan") {
        "Wi-Fi".into()
    } else if usb || d.starts_with("enx") || d.starts_with("usb") {
        "USB Ethernet".into()
    } else if d.starts_with("en") || d.starts_with("eth") {
        "Ethernet".into()
    } else if d.starts_with("utun") || d.starts_with("tun") || d.starts_with("wg") || d.starts_with("tailscale") || d.starts_with("ppp") || d.starts_with("ipsec") {
        "VPN".into()
    } else {
        device.to_string()
    }
}

#[cfg(windows)]
fn interfaces() -> Vec<(String, String, Ipv4Addr)> {
    use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut out = Vec::new();
    let mut size: u32 = 32 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    let mut ok = false;
    for _ in 0..4 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer is `size` bytes, 8-byte aligned, as the call asks.
        let r = unsafe { GetAdaptersAddresses(AF_INET.0 as u32, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER, None, Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut size) };
        if r == 0 {
            ok = true;
            break;
        }
        // ERROR_BUFFER_OVERFLOW: `size` now says how much
        if r != 111 {
            break;
        }
    }
    if !ok {
        return out;
    }
    // SAFETY: a list Windows wrote into `buf`, read while `buf` lives.
    unsafe {
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            // (24 = loopback)
            if a.OperStatus == IfOperStatusUp && a.IfType != 24 {
                let friendly = a.FriendlyName.to_string().unwrap_or_default();
                let description = a.Description.to_string().unwrap_or_default();
                let mut u = a.FirstUnicastAddress;
                while !u.is_null() {
                    let ua = &*u;
                    let sa = ua.Address.lpSockaddr;
                    if !sa.is_null() && (*sa).sa_family == AF_INET {
                        let sin = &*(sa as *const SOCKADDR_IN);
                        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.S_un.S_addr));
                        out.push((description.clone(), friendly.clone(), ip));
                    }
                    u = ua.Next;
                }
            }
            p = a.Next;
        }
    }
    out
}

#[cfg(not(any(unix, windows)))]
fn interfaces() -> Vec<(String, String, Ipv4Addr)> {
    Vec::new()
}

/// Free space where `path` (or the nearest folder above it that exists) is, in bytes.
#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    let mut at = path;
    while !at.exists() {
        at = at.parent()?;
    }
    let c = std::ffi::CString::new(at.as_os_str().to_string_lossy().as_bytes()).ok()?;
    // SAFETY: statvfs fills the struct given for a path that is a valid C string.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut st) != 0 {
            return None;
        }
        Some(st.f_bavail as u64 * st.f_frsize as u64)
    }
}

/// Free space where `path` (or the nearest folder above it that exists) is, in bytes (Windows:
/// what this user may use, quotas counted).
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let mut at = path;
    while !at.exists() {
        at = at.parent()?;
    }
    let wide: Vec<u16> = at.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path, and a u64 for the answer; the other two are optional
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut free), None, None).ok()? };
    Some(free)
}

#[cfg(not(any(unix, windows)))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

/// What the computer has to send (shown on the phone before it starts).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct About {
    pub app: String,
    /// What the backup will hold (sizes now; the indexes only when sent).
    pub sizes: Sizes,
    pub indexes: bool,
    /// The library's own id (what an unfinished copy on the phone is matched by).
    #[serde(default)]
    pub library: String,
}

/// What an unfinished copy's mark says (`backup::PARTIAL_MARK`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Partial {
    library: String,
    app: String,
    started: i64,
}

/// What we ask the computer for when going on with a copy: the files here whole.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Resume {
    have: HashMap<String, u64>,
}

impl About {
    /// The bytes the phone will receive and keep.
    pub fn total(&self) -> u64 {
        self.sizes.messages + self.sizes.database + self.sizes.other + if self.indexes { self.sizes.indexes } else { 0 }
    }
}

// ------------------------------------------------------------------ the computer

/// The computer listening for a phone.
pub struct Sender {
    listener: TcpListener,
    pub offer: Offer,
    /// The mail servers' passwords go along (always, but in tests: the Keychain would ask).
    passwords: bool,
    /// Also reaches iPhones over their USB cable (always, but in tests that don't ask for it).
    usb: bool,
}

/// Starts listening for the phone (port `PORT`, else any free one): on the one address chosen
/// (a USB Ethernet cable to the phone, say), else on every network of this computer.
pub fn offer_to_phone(only: Option<IpAddr>) -> Result<Sender> {
    let at = only.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    let listener = TcpListener::bind((at, PORT)).or_else(|_| TcpListener::bind((at, 0))).map_err(|e| Error::Other(format!("Eleonora can't listen on {}: {e}", if only.is_some() { at.to_string() } else { "the network".into() })))?;
    let port = listener.local_addr().map_err(|e| Error::Other(format!("the network: {e}")))?.port();
    let addresses = match only {
        Some(ip) => vec![ip],
        None => local_addresses(),
    };
    if addresses.is_empty() {
        return Err(Error::Other("This computer isn't on a network: connect it to the same Wi-Fi or network as the phone.".into()));
    }
    Ok(Sender { listener, offer: Offer { addresses, port, secret: new_secret()? }, passwords: true, usb: !cfg!(test) })
}

/// The backup's own progress lines, said as sending.
struct Sending<'a>(&'a dyn Progress);

impl Progress for Sending<'_> {
    fn report(&self, done: u64, total: u64, stage: &str) {
        let stage = stage.replace("Backing up:", "Sending to the phone:").replace("Finishing the backup", "Finishing");
        self.0.report(done, total, &stage);
    }
    fn canceled(&self) -> bool {
        self.0.canceled()
    }
}

impl Sender {
    /// Sends no passwords (the phone asks for them again).
    pub fn without_passwords(mut self) -> Sender {
        self.passwords = false;
        self
    }

    /// The QR code, as an SVG picture.
    pub fn qr_svg(&self) -> Result<String> {
        qr_svg(&self.offer.text())
    }

    /// Waits for the phone (up to 30 minutes, or until stopped; the copy itself has no limit) and sends it the library's
    /// backup. A phone that stops part way may try again while the code is shown. `hold`: asked
    /// to pause the download before the backup (true) and let it go after (false).
    pub fn serve(self, root: &Path, indexes: bool, hold: &dyn Fn(bool), progress: &dyn Progress) -> Result<BackupReport> {
        self.listener.set_nonblocking(true).map_err(|e| Error::Other(format!("the network: {e}")))?;
        let token = self.offer.token();
        let mut idle = Instant::now();
        let mut refused = 0;
        let (tx, rx) = mpsc::channel();
        let usb = if self.usb { Some(UsbWatch::start(tx)) } else { None };
        let mut told_usb = false;
        progress.report(0, 0, &format!("Waiting for the phone (scan the code, or type {} and the code)…", self.offer.shown_address()));
        loop {
            if progress.canceled() {
                return Err(Error::Canceled);
            }
            if idle.elapsed() > WAIT {
                return Err(Error::Other("No phone connected in 30 minutes: the code no longer works (start again to show a new one).".into()));
            }
            if !told_usb && usb.as_ref().is_some_and(|u| u.seen.load(Ordering::Relaxed)) {
                told_usb = true;
                progress.report(0, 0, "An iPhone is on this computer's USB cable: scan the code with it and the copy goes over the cable (tap Trust on the phone if it asks).");
            }
            // a request over an iPhone's USB cable, else one from the network
            let (mut link, path, body, by_usb) = match rx.try_recv() {
                Ok((link, path, body)) => (link, path, body, true),
                Err(_) => {
                    let stream = match self.listener.accept() {
                        Ok((s, _)) => s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(100));
                            continue;
                        }
                        Err(e) => return Err(Error::Other(format!("the network: {e}"))),
                    };
                    let _ = stream.set_nonblocking(false);
                    let mut link = Link::Tcp(stream);
                    let _ = link.set_read_timeout(Some(Duration::from_secs(15)));
                    let Ok((path, body)) = read_request(&mut link) else { continue };
                    (link, path, body, false)
                }
            };
            idle = Instant::now();
            let _ = link.set_read_timeout(Some(Duration::from_secs(15)));
            let _ = link.set_write_timeout(Some(Duration::from_secs(600)));
            let Some(rest) = path.strip_prefix('/').and_then(|p| p.strip_prefix(token.as_str())) else {
                refused += 1;
                let _ = respond(&mut link, "404 Not Found", "text/plain", b"not here");
                // (160 random bits can't be guessed; this only stops something knocking forever)
                if refused >= 50 {
                    return Err(Error::Other("Too many requests with the wrong code: stopped.".into()));
                }
                continue;
            };
            match rest {
                "/about" => {
                    let about = About { app: format!("Eleonora {}", env!("CARGO_PKG_VERSION")), sizes: crate::backup::sizes(root)?, indexes, library: crate::backup::library_id(root) };
                    let _ = respond(&mut link, "200 OK", "application/json", &serde_json::to_vec(&about)?);
                    progress.report(0, 0, if by_usb { "The iPhone is connected by its USB cable: waiting for it to start…" } else { "The phone is connected: waiting for it to start…" });
                }
                "/backup" => match self.send(link, root, indexes, serde_json::from_slice::<Resume>(&body).unwrap_or_default().have, hold, progress) {
                    Ok(report) => return Ok(report),
                    Err(Error::Canceled) => return Err(Error::Canceled),
                    Err(e) => {
                        idle = Instant::now();
                        progress.report(0, 0, &format!("The phone stopped receiving ({e}). Waiting for it to try again…"));
                    }
                },
                _ => {
                    let _ = respond(&mut link, "404 Not Found", "text/plain", b"not here");
                }
            }
        }
    }

    fn send(&self, stream: Link, root: &Path, indexes: bool, have: HashMap<String, u64>, hold: &dyn Fn(bool), progress: &dyn Progress) -> Result<BackupReport> {
        if !have.is_empty() {
            let bytes: u64 = have.values().sum();
            progress.report(0, 0, &format!("The phone already has {:.1} GB of it: sending the rest…", bytes as f64 / 1e9));
        }
        let mut out = BufWriter::with_capacity(1 << 20, stream);
        out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").map_err(|e| Error::Other(format!("the network: {e}")))?;
        let options = BackupOptions { password: Some(self.offer.secret.clone()), indexes, passwords: self.passwords, have, ..Default::default() };
        hold(true);
        struct Let<'a>(&'a dyn Fn(bool));
        impl Drop for Let<'_> {
            fn drop(&mut self) {
                (self.0)(false)
            }
        }
        let _let = Let(hold);
        // the download lets go of the library once its step ends
        let started = Instant::now();
        loop {
            match crate::backup::back_up_to(root, &options, &mut out, &Sending(progress)) {
                Err(Error::Other(e)) if e.contains("being written") && started.elapsed() < Duration::from_secs(300) && !progress.canceled() => {
                    progress.report(0, 0, &format!("Pausing the download ({} s)…", started.elapsed().as_secs()));
                    std::thread::sleep(Duration::from_millis(500));
                }
                other => return other,
            }
        }
    }
}

/// Looks for iPhones on a USB cable while the computer waits (a thread): keeps one connection
/// open to Eleonora on each phone that's listening, and hands each request that comes over one
/// to `serve`. Stops when dropped.
struct UsbWatch {
    stop: Arc<AtomicBool>,
    /// Some iPhone is on a cable (said once on the computer).
    seen: Arc<AtomicBool>,
    /// Copies of the connections still waiting for a request (closed on Stop), by phone.
    waiting: Arc<Mutex<Vec<(u64, Link)>>>,
}

impl UsbWatch {
    fn start(tx: mpsc::Sender<(Link, String, Vec<u8>)>) -> UsbWatch {
        let (stop, seen, waiting) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
        let watch = UsbWatch { stop: stop.clone(), seen: seen.clone(), waiting: waiting.clone() };
        std::thread::spawn(move || {
            // phones with a connection waiting for their next request (one each)
            let busy: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
            while !stop.load(Ordering::Relaxed) {
                let phones = crate::usbmux::devices().unwrap_or_default();
                if !phones.is_empty() {
                    seen.store(true, Ordering::Relaxed);
                }
                for id in phones {
                    if busy.lock().map(|b| b.contains(&id)).unwrap_or(true) {
                        continue;
                    }
                    // refused = the phone isn't listening (yet): asked again in a second
                    let Ok(link) = crate::usbmux::connect(id, USB_PORT_NOW.load(Ordering::Relaxed)) else { continue };
                    if let Ok(mut w) = waiting.lock() {
                        if let Ok(c) = link.try_clone() {
                            w.push((id, c));
                        }
                    }
                    if let Ok(mut b) = busy.lock() {
                        b.push(id);
                    }
                    let (tx, busy, stop, waiting) = (tx.clone(), busy.clone(), stop.clone(), waiting.clone());
                    std::thread::spawn(move || {
                        let mut link = link;
                        // the phone sends its request when it takes this connection: no time limit
                        let request = read_request(&mut link);
                        // (the copy kept for Stop would keep the connection open after the answer:
                        // the phone reads to its end)
                        if let Ok(mut w) = waiting.lock() {
                            w.retain(|(x, _)| *x != id);
                        }
                        if let Ok((path, body)) = request {
                            if !stop.load(Ordering::Relaxed) {
                                let _ = tx.send((link, path, body));
                            }
                        }
                        if let Ok(mut b) = busy.lock() {
                            b.retain(|x| *x != id);
                        }
                    });
                }
                for _ in 0..10 {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        watch
    }
}

impl Drop for UsbWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // connections still waiting for a request are closed (their threads end)
        if let Ok(w) = self.waiting.lock() {
            for (_, link) in w.iter() {
                link.shutdown();
            }
        }
    }
}

/// The largest request body (the list of files a phone has whole: a 200 GB library is about
/// a thousand packs and index files).
const MAX_BODY: usize = 16 << 20;

/// An HTTP request's path and body (GET, or POST with a body of at most `MAX_BODY`).
fn read_request(stream: &mut Link) -> Result<(String, Vec<u8>)> {
    let mut reader = BufReader::new((&mut *stream).take(8192 + MAX_BODY as u64));
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| Error::Other(format!("the network: {e}")))?;
    // the rest of the request's head
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h).map_err(|e| Error::Other(format!("the network: {e}")))?;
        if n == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        if let Some((name, value)) = h.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().map_err(|_| Error::Other("not a request".into()))?;
            }
        }
    }
    let mut words = line.split_whitespace();
    let (method, path) = (words.next(), words.next());
    if length > MAX_BODY || !matches!(method, Some("GET" | "POST")) {
        return Err(Error::Other("not a request".into()));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).map_err(|e| Error::Other(format!("the network: {e}")))?;
    Ok((path.unwrap_or_default().to_string(), body))
}

fn respond(stream: &mut Link, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    stream.write_all(body)?;
    stream.flush()
}

// ------------------------------------------------------------------ the phone

thread_local! {
    /// The phone also waits for the computer over the USB cable (iPhones; tests that ask).
    static USB_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(cfg!(target_os = "ios")) };
}
/// The phone's listener for the computer over USB, open while a copy is being set up or made.
static USB_LISTENER: Mutex<Option<TcpListener>> = Mutex::new(None);
/// The computer was reached over the cable before (wait for it longer); USB was waited for once.
static USB_SEEN: AtomicBool = AtomicBool::new(false);
static USB_WAITED: AtomicBool = AtomicBool::new(false);

/// The phone's USB listener (opened the first time: on the phone itself only, never the network).
fn usb_listener() -> Option<TcpListener> {
    if !USB_HERE.with(|u| u.get()) {
        return None;
    }
    let mut l = USB_LISTENER.lock().ok()?;
    if l.is_none() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, USB_PORT_NOW.load(Ordering::Relaxed))).ok()?;
        listener.set_nonblocking(true).ok()?;
        *l = Some(listener);
    }
    l.as_ref()?.try_clone().ok()
}

/// Stops waiting for the computer over USB (the copy ended).
pub fn stop_usb() {
    if let Ok(mut l) = USB_LISTENER.lock() {
        *l = None;
    }
    USB_SEEN.store(false, Ordering::Relaxed);
    USB_WAITED.store(false, Ordering::Relaxed);
}

/// A connection the computer opened over the USB cable, waited for up to `wait`.
fn usb_link(wait: Duration) -> Option<TcpStream> {
    let listener = usb_listener()?;
    let until = Instant::now() + wait;
    loop {
        match listener.accept() {
            Ok((s, _)) => {
                let _ = s.set_nonblocking(false);
                USB_SEEN.store(true, Ordering::Relaxed);
                return Some(s);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return None,
        }
    }
}

/// Connects to the computer: over the USB cable when it's there (an iPhone: the computer looks
/// every second, so the first time it's given 3 seconds to find the phone), else to the first of
/// its addresses that answers, else the cable once more for half a minute. Also says whether it's
/// the cable.
fn connect(offer: &Offer) -> Result<(TcpStream, bool)> {
    if usb_listener().is_some() {
        let wait = if USB_SEEN.load(Ordering::Relaxed) {
            Duration::from_secs(10)
        } else if !USB_WAITED.swap(true, Ordering::Relaxed) {
            Duration::from_secs(3)
        } else {
            Duration::ZERO
        };
        if let Some(s) = usb_link(wait) {
            return Ok((s, true));
        }
    }
    let mut last = String::new();
    for ip in &offer.addresses {
        match TcpStream::connect_timeout(&SocketAddr::new(*ip, offer.port), Duration::from_secs(5)) {
            Ok(s) => return Ok((s, false)),
            Err(e) => last = format!("{ip}:{}: {e}", offer.port),
        }
    }
    if usb_listener().is_some() {
        if let Some(s) = usb_link(Duration::from_secs(30)) {
            return Ok((s, true));
        }
        return Err(Error::Network(format!(
            "The phone can't reach the computer ({last}), and no connection came over a USB cable. Both must be on the same Wi-Fi or network, or the phone plugged into the computer (with Apple's Devices app or iTunes on Windows), and Copy to a Phone must still be open on the computer."
        )));
    }
    Err(Error::Network(format!(
        "The phone can't reach the computer ({last}). Both must be on the same Wi-Fi or network, Copy to a Phone must still be open on the computer, and its firewall must let Eleonora accept connections."
    )))
}

/// Asks the computer for `what` (with a body: POST); the answer's body as a stream.
fn get(offer: &Offer, what: &str, body: Option<&[u8]>, timeout: Duration) -> Result<BufReader<TcpStream>> {
    // a connection over USB may be one the computer had left waiting and then let go: try another
    let mut tries = 0;
    loop {
        let (stream, usb) = connect(offer)?;
        match get_on(stream, offer, what, body, timeout) {
            Err(Error::Network(_)) if usb && tries < 3 => tries += 1,
            other => return other,
        }
    }
}

fn get_on(mut stream: TcpStream, offer: &Offer, what: &str, body: Option<&[u8]>, timeout: Duration) -> Result<BufReader<TcpStream>> {
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let sent = match body {
        Some(b) => write!(stream, "POST /{}/{what} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", offer.token(), offer.shown_address(), b.len()).and_then(|_| stream.write_all(b)),
        None => write!(stream, "GET /{}/{what} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", offer.token(), offer.shown_address()),
    };
    sent.map_err(|e| Error::Network(format!("the computer: {e}")))?;
    let mut reader = BufReader::with_capacity(1 << 20, stream);
    let mut status = String::new();
    reader.read_line(&mut status).map_err(|e| Error::Network(format!("the computer didn't answer: {e}")))?;
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h).map_err(|e| Error::Network(format!("the computer: {e}")))?;
        if n == 0 || h == "\r\n" || h == "\n" {
            break;
        }
    }
    match status.split_whitespace().nth(1) {
        Some("200") => Ok(reader),
        Some("404") => Err(Error::Other("The computer doesn't know that code any more: start Copy to a Phone there again and scan the new one.".into())),
        _ => Err(Error::Other(format!("The computer answered oddly ({}).", status.trim()))),
    }
}

/// What the computer will send.
pub fn about(offer: &Offer) -> Result<About> {
    let mut body = Vec::new();
    get(offer, "about", None, Duration::from_secs(60))?.take(1 << 20).read_to_end(&mut body).map_err(|e| Error::Network(format!("the computer: {e}")))?;
    Ok(serde_json::from_slice(&body)?)
}

/// Where a copy of the computer's library goes on this phone: the unfinished copy of the same
/// library when there is one (it goes on from there), else a new empty folder
/// (`library::restore_target`). Unfinished copies of other libraries are deleted: only one
/// library can be picked up again, and they take space.
pub fn destination(about: &About) -> Option<PathBuf> {
    let usual = crate::library::default_library_path()?;
    let name = usual.file_name()?.to_string_lossy().to_string();
    let mut found = None;
    let siblings: Vec<PathBuf> = usual
        .parent()
        .and_then(|p| std::fs::read_dir(p).ok())
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&name))).collect())
        .unwrap_or_default();
    for dir in siblings {
        let Some(mark) = partial_of(&dir) else { continue };
        if found.is_none() && !about.library.is_empty() && mark.library == about.library {
            found = Some(dir);
        } else {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    found.or_else(crate::library::restore_target)
}

/// The mark of an unfinished copy in `dir`, if it has one.
fn partial_of(dir: &Path) -> Option<Partial> {
    serde_json::from_slice(&std::fs::read(dir.join(crate::backup::PARTIAL_MARK)).ok()?).ok()
}

/// How long the phone keeps trying by itself after the copy is cut off, and how often.
const RETRY_FOR: Duration = Duration::from_secs(10 * 60);

/// Fetches the computer's backup and restores it into `dest` as it arrives: an empty folder, or
/// the unfinished copy of the same library (`destination`), which goes on from where it stopped.
/// Cut off, it tries again by itself for 10 minutes; after that (or Stop) the folder stays, marked,
/// for the next try.
pub fn receive(offer: &Offer, dest: &Path, progress: &dyn Progress) -> Result<RestoreReport> {
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            stop_usb();
        }
    }
    let _done = Done;
    progress.report(0, 0, "Connecting to the computer…");
    let about = about(offer)?;
    let resuming = partial_of(dest).is_some_and(|m| !about.library.is_empty() && m.library == about.library);
    if !resuming {
        if dest.exists() && std::fs::read_dir(dest).context(|| format!("reading {}", dest.display()))?.next().is_some() {
            return Err(Error::Other(format!("{} isn't empty: Eleonora copies into an empty folder", dest.display())));
        }
        std::fs::create_dir_all(dest).context(|| format!("creating {}", dest.display()))?;
        let mark = Partial { library: about.library.clone(), app: about.app.clone(), started: crate::library::now() };
        std::fs::write(dest.join(crate::backup::PARTIAL_MARK), serde_json::to_vec(&mark)?).context(|| format!("writing in {}", dest.display()))?;
    }
    // room for it all, checked before anything is written (the indexes, when not sent, are built
    // here after: about a tenth more); what an unfinished copy holds already counts
    let here: u64 = crate::backup::files_in(dest).iter().map(|(_, s)| s).sum();
    let need = (about.total() + if about.indexes { 0 } else { about.sizes.messages / 10 } + (1 << 30)).saturating_sub(here);
    if let Some(free) = free_space(dest) {
        if free < need {
            return Err(Error::Other(format!(
                "This phone has {:.1} GB free, and the computer's Eleonora needs about {:.1} GB more here. Free some space on the phone, or leave the search indexes out on the computer, then try again.",
                free as f64 / 1e9,
                need as f64 / 1e9
            )));
        }
    }
    let cut_off = Instant::now();
    let mut tries = 0u32;
    loop {
        match receive_once(offer, dest, progress) {
            Ok(report) => {
                let _ = std::fs::remove_file(dest.join(crate::backup::PARTIAL_MARK));
                return Ok(report);
            }
            Err(e) if dropped(&e) && cut_off.elapsed() < RETRY_FOR && !progress.canceled() => {
                tries += 1;
                let wait = Duration::from_secs((5u64 << tries.min(3)).min(30));
                let until = Instant::now() + wait;
                while Instant::now() < until {
                    if progress.canceled() {
                        return Err(Error::Canceled);
                    }
                    progress.report(0, 0, &format!("The connection to the computer dropped ({e}). Trying again in {} s (try {tries}); what came already is kept…", until.saturating_duration_since(Instant::now()).as_secs() + 1));
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            Err(e) => return Err(e),
        }
    }
}

/// Whether the copy failed because the connection went (tried again), not for a reason that
/// trying again won't change.
fn dropped(e: &Error) -> bool {
    match e {
        Error::Network(_) => true,
        Error::Other(m) => m.contains("cut short") || m.contains("the network"),
        _ => false,
    }
}

/// One try: tells the computer which files are here whole and restores the stream.
fn receive_once(offer: &Offer, dest: &Path, progress: &dyn Progress) -> Result<RestoreReport> {
    let have: HashMap<String, u64> = crate::backup::files_in(dest).into_iter().filter(|(rel, size)| *size >= crate::backup::KEEP_AT_LEAST && rel != crate::library::DB_FILE).collect();
    let body = serde_json::to_vec(&Resume { have })?;
    // (the computer copies its database before the first byte comes: minutes on a big library)
    let mut reader = get(offer, "backup", Some(&body), Duration::from_secs(30 * 60))?;
    progress.report(0, 0, "The computer is preparing the backup (copying its database)…");
    let header = crate::backup::read_header(&mut reader).map_err(|e| match e {
        Error::Other(m) if m.contains("isn't") || m.contains("cut") => Error::Network(format!("the computer stopped answering ({m})")),
        e => e,
    })?;
    crate::backup::resume_rest(reader, &header, dest, Some(&offer.secret), progress)
}

// ------------------------------------------------------------------ QR codes

/// A QR code of `text` as an SVG picture (black on white, with the quiet border readers need).
pub fn qr_svg(text: &str) -> Result<String> {
    let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M).map_err(|e| Error::Other(format!("QR code: {e}")))?;
    let w = code.width();
    let colors = code.to_colors();
    let size = w + 8;
    let mut path = String::new();
    for (i, c) in colors.iter().enumerate() {
        if *c == qrcode::Color::Dark {
            path.push_str(&format!("M{} {}h1v1h-1z", i % w + 4, i / w + 4));
        }
    }
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" shape-rendering="crispEdges" role="img" aria-label="QR code for Eleonora on the phone"><rect width="{size}" height="{size}" fill="#fff"/><path d="{path}" fill="#000"/></svg>"##
    ))
}

/// A QR code of `text` drawn with block characters, for a terminal (dark on a light terminal).
pub fn qr_text(text: &str) -> Result<String> {
    let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M).map_err(|e| Error::Other(format!("QR code: {e}")))?;
    Ok(code.render::<qrcode::render::unicode::Dense1x2>().dark_color(qrcode::render::unicode::Dense1x2::Light).light_color(qrcode::render::unicode::Dense1x2::Dark).build())
}

/// Reads a QR code in a grayscale picture (`width` × `height`, one byte a pixel): its text.
pub fn read_qr(width: usize, height: usize, gray: &[u8]) -> Option<String> {
    if width == 0 || height == 0 || gray.len() < width * height {
        return None;
    }
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| gray[y * width + x]);
    image.detect_grids().into_iter().find_map(|g| g.decode().ok().map(|(_, text)| text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;

    #[test]
    fn codes_read_back_from_the_qr_text_and_as_typed() {
        let offer = Offer { addresses: vec!["192.168.1.20".parse().unwrap(), "100.64.1.2".parse().unwrap()], port: 47893, secret: new_secret().unwrap() };
        assert_eq!(offer.secret.len(), 32);
        assert_eq!(Offer::parse(&offer.text()).unwrap(), offer);
        let typed = Offer::typed(" 192.168.1.20:47893 ", &offer.shown_code().to_lowercase()).unwrap();
        assert_eq!((typed.secret.as_str(), typed.port), (offer.secret.as_str(), 47893));
        assert_eq!(Offer::typed("192.168.1.20", &offer.secret).unwrap().port, PORT);
        // a 0 typed for O, 1 for I
        assert_eq!(normal_code(&"O".repeat(32).replace('O', "0")).unwrap(), "O".repeat(32));
        assert!(normal_code("ABCD").is_err());
        assert!(Offer::parse("https://example.com").is_err());
        assert!(Offer::typed("not an address", &offer.secret).is_err());
    }

    #[test]
    fn a_qr_code_made_here_reads_back() {
        let text = Offer { addresses: vec!["192.168.1.20".parse().unwrap()], port: 47893, secret: new_secret().unwrap() }.text();
        let code = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M).unwrap();
        let (w, scale, quiet) = (code.width(), 6, 4);
        let side = (w + 2 * quiet) * scale;
        let colors = code.to_colors();
        let gray: Vec<u8> = (0..side * side)
            .map(|i| {
                let (x, y) = ((i % side) / scale, (i / side) / scale);
                let dark = x >= quiet && y >= quiet && x < w + quiet && y < w + quiet && colors[(y - quiet) * w + x - quiet] == qrcode::Color::Dark;
                if dark { 20 } else { 235 }
            })
            .collect();
        assert_eq!(read_qr(side, side, &gray).as_deref(), Some(text.as_str()));
        assert!(qr_svg(&text).unwrap().starts_with("<svg"));
        assert_eq!(read_qr(10, 10, &[255u8; 100]), None);
    }

    #[test]
    fn a_library_streams_to_the_phone_and_a_wrong_code_gets_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::backup::tests_support::library(dir.path());
        let sender = offer_to_phone_on(Ipv4Addr::LOCALHOST).unwrap();
        let offer = sender.offer.clone();
        let root2 = root.clone();
        let serving = std::thread::spawn(move || sender.serve(&root2, true, &|_| {}, &Silent));

        let wrong = Offer { secret: new_secret().unwrap(), ..offer.clone() };
        assert!(about(&wrong).unwrap_err().to_string().contains("doesn't know that code"));
        let a = about(&offer).unwrap();
        assert!(a.indexes && a.sizes.messages > 0 && a.total() > 0);
        let dest = dir.path().join("phone library");
        let r = receive(&offer, &dest, &Silent).unwrap();
        assert!(!r.rebuild_indexes && r.files > 0);
        let sent = serving.join().unwrap().unwrap();
        assert_eq!(sent.files, r.files);
        let l = crate::Library::open(&dest, crate::library::Access::Read, &Silent).unwrap();
        assert_eq!(l.count(&[]).unwrap(), 30);
    }

    #[test]
    fn a_copy_cut_off_goes_on_from_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::backup::tests_support::library(dir.path());
        let dest = dir.path().join("phone library");
        let send = |root: &Path| {
            let sender = offer_to_phone_on(Ipv4Addr::LOCALHOST).unwrap();
            let offer = sender.offer.clone();
            let root = root.to_path_buf();
            (offer, std::thread::spawn(move || sender.serve(&root, true, &|_| {}, &Silent)))
        };
        let (offer, serving) = send(&root);
        receive(&offer, &dest, &Silent).unwrap();
        serving.join().unwrap().unwrap();
        assert!(!dest.join(crate::backup::PARTIAL_MARK).exists());

        // as if it had been cut off: still marked, a pack missing, one cut short, a stray file
        let mark = Partial { library: crate::backup::library_id(&root), app: "test".into(), started: 0 };
        std::fs::write(dest.join(crate::backup::PARTIAL_MARK), serde_json::to_vec(&mark).unwrap()).unwrap();
        let files = crate::backup::files_in(&dest);
        let packs: Vec<&(String, u64)> = files.iter().filter(|(r, _)| r.starts_with("packs/")).collect();
        assert!(!packs.is_empty());
        std::fs::remove_file(dest.join(&packs[0].0)).unwrap();
        let index_file = files.iter().find(|(r, s)| r.starts_with("index/") && *s > 100).unwrap();
        std::fs::OpenOptions::new().write(true).open(dest.join(&index_file.0)).unwrap().set_len(index_file.1 / 2).unwrap();
        std::fs::write(dest.join("left over.bin"), b"half a file").unwrap();

        let (offer, serving) = send(&root);
        let about = about(&offer).unwrap();
        assert_eq!(about.library, mark.library);
        let r = receive(&offer, &dest, &Silent).unwrap();
        let sent = serving.join().unwrap().unwrap();
        assert!(r.kept > 0 && sent.kept == r.kept, "kept {} / {}", r.kept, sent.kept);
        assert!(r.files >= 3 && r.files == sent.files, "sent again {} / {}", r.files, sent.files);
        assert!(!dest.join("left over.bin").exists() && !dest.join(crate::backup::PARTIAL_MARK).exists());
        assert_eq!(std::fs::metadata(dest.join(&index_file.0)).unwrap().len(), index_file.1);
        let l = crate::Library::open(&dest, crate::library::Access::Read, &Silent).unwrap();
        assert_eq!(l.count(&[]).unwrap(), 30);
    }

    #[test]
    fn an_iphone_on_a_usb_cable_gets_the_library_with_no_network() {
        let dir = tempfile::tempdir().unwrap();
        let root = crate::backup::tests_support::library(dir.path());
        // Apple's USB service, standing in: "the phone" is this computer's own port
        crate::usbmux::use_service_at(Some(&crate::usbmux::stand_in().to_string()));
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        USB_PORT_NOW.store(free, Ordering::Relaxed);
        let mut sender = offer_to_phone_on(Ipv4Addr::LOCALHOST).unwrap();
        sender.usb = true;
        // the network the code names can't be reached: only the cable can
        let offer = Offer { port: 1, ..sender.offer.clone() };
        let root2 = root.clone();
        let serving = std::thread::spawn(move || sender.serve(&root2, true, &|_| {}, &Silent));
        USB_HERE.with(|u| u.set(true));
        let a = about(&offer).unwrap();
        assert!(a.sizes.messages > 0);
        assert!(USB_SEEN.load(Ordering::Relaxed));
        let dest = dir.path().join("phone library");
        let r = receive(&offer, &dest, &Silent).unwrap();
        let sent = serving.join().unwrap().unwrap();
        assert_eq!(sent.files, r.files);
        let l = crate::Library::open(&dest, crate::library::Access::Read, &Silent).unwrap();
        assert_eq!(l.count(&[]).unwrap(), 30);
        assert!(USB_LISTENER.lock().unwrap().is_none());
        assert_eq!(crate::usbmux::devices().unwrap(), vec![7]);
        crate::usbmux::use_service_at(None);
    }

    /// `offer_to_phone`, offering only `ip` (tests: this computer to itself).
    fn offer_to_phone_on(ip: Ipv4Addr) -> Result<Sender> {
        let sender = offer_to_phone(Some(IpAddr::V4(ip)))?.without_passwords();
        assert_eq!(sender.offer.addresses, vec![IpAddr::V4(ip)]);
        Ok(sender)
    }

    #[test]
    fn networks_for_virtual_machines_are_left_out() {
        assert!(virtual_only("docker0", ""));
        assert!(virtual_only("bridge100", ""));
        assert!(virtual_only("Hyper-V Virtual Ethernet Adapter", "vEthernet (WSL)"));
        assert!(!virtual_only("en7", "USB 10/100/1000 LAN"));
        assert!(!virtual_only("Realtek USB GbE Family Controller", "Ethernet 2"));
        assert!(phone_cable("Remote NDIS based Internet Sharing Device", "Ethernet 3"));
        assert!(phone_cable("Apple Mobile Device Ethernet", "Ethernet 4"));
        assert!(phone_cable("en9", "iPhone USB"));
        assert!(!phone_cable("Realtek USB GbE Family Controller", "Ethernet 2"));
        // every network listed is up and not this computer talking to itself
        assert!(networks().iter().all(|n| !matches!(n.ip, IpAddr::V4(v) if v.is_loopback())));
    }
}
