//! Reaching an iPhone or iPad over its USB cable, with no network.
//!
//! Apple's own USB service ("usbmuxd": built into the Mac, the Apple Mobile Device Service that
//! Apple's Devices app or iTunes installs on Windows, the usbmuxd daemon on Linux) lists the
//! iPhones on a cable and opens a connection from this computer to a port an app on the phone
//! listens on. That's all Eleonora asks of it: its protocol's two messages (ListDevices,
//! Connect), XML property lists after a 16-byte header. Nothing of Apple's is linked in.
//!
//! The phone has to trust this computer (it asks "Trust This Computer?" the first time it's
//! plugged in).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::error::{Error, Result};

/// A connection to the phone (or to the USB service), whatever carries it.
pub enum Link {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
}

impl Link {
    pub fn set_read_timeout(&self, t: Option<Duration>) -> std::io::Result<()> {
        match self {
            Link::Tcp(s) => s.set_read_timeout(t),
            #[cfg(unix)]
            Link::Unix(s) => s.set_read_timeout(t),
        }
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> std::io::Result<()> {
        match self {
            Link::Tcp(s) => s.set_write_timeout(t),
            #[cfg(unix)]
            Link::Unix(s) => s.set_write_timeout(t),
        }
    }

    pub fn try_clone(&self) -> std::io::Result<Link> {
        Ok(match self {
            Link::Tcp(s) => Link::Tcp(s.try_clone()?),
            #[cfg(unix)]
            Link::Unix(s) => Link::Unix(s.try_clone()?),
        })
    }

    /// Ends the connection both ways (a thread waiting to read from it is let go).
    pub fn shutdown(&self) {
        let _ = match self {
            Link::Tcp(s) => s.shutdown(std::net::Shutdown::Both),
            #[cfg(unix)]
            Link::Unix(s) => s.shutdown(std::net::Shutdown::Both),
        };
    }
}

impl Read for Link {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Link::Tcp(s) => s.read(buf),
            #[cfg(unix)]
            Link::Unix(s) => s.read(buf),
        }
    }
}

impl Write for Link {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Link::Tcp(s) => s.write(buf),
            #[cfg(unix)]
            Link::Unix(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Link::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Link::Unix(s) => s.flush(),
        }
    }
}

/// Where the USB service listens: `USBMUXD_SOCKET_ADDRESS` (as libimobiledevice reads it:
/// `UNIX:/path` or `host:port`), else the system's usual place.
fn service_address() -> String {
    if let Some(a) = override_address() {
        return a;
    }
    if let Ok(a) = std::env::var("USBMUXD_SOCKET_ADDRESS") {
        if !a.trim().is_empty() {
            return a.trim().to_string();
        }
    }
    if cfg!(windows) { "127.0.0.1:27015".into() } else { "UNIX:/var/run/usbmuxd".into() }
}

static OVERRIDE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn override_address() -> Option<String> {
    OVERRIDE.lock().ok()?.clone()
}

/// Points this process at another USB service (tests: a stand-in on a local port).
pub fn use_service_at(address: Option<&str>) {
    if let Ok(mut o) = OVERRIDE.lock() {
        *o = address.map(str::to_string);
    }
}

fn open_service() -> Result<Link> {
    let address = service_address();
    let link = if let Some(path) = address.strip_prefix("UNIX:") {
        #[cfg(unix)]
        {
            Link::Unix(std::os::unix::net::UnixStream::connect(path).map_err(|e| Error::Other(format!("Apple's USB service ({path}): {e}")))?)
        }
        #[cfg(not(unix))]
        {
            return Err(Error::Other(format!("Apple's USB service at {path} can't be reached on this system")));
        }
    } else {
        let to: std::net::SocketAddr = address.parse().map_err(|_| Error::Other(format!("Apple's USB service: “{address}” isn't an address")))?;
        Link::Tcp(TcpStream::connect_timeout(&to, Duration::from_secs(2)).map_err(|e| Error::Other(format!("Apple's USB service ({address}): {e}")))?)
    };
    let _ = link.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = link.set_write_timeout(Some(Duration::from_secs(10)));
    Ok(link)
}

/// The protocol's version 1 (property lists) and its message type 8 (a property list).
const VERSION: u32 = 1;
const PLIST: u32 = 8;

fn plist(entries: &[(&str, Value)]) -> String {
    let mut body = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n");
    for (k, v) in entries {
        body.push_str(&format!("\t<key>{k}</key>\n"));
        match v {
            Value::Text(t) => body.push_str(&format!("\t<string>{t}</string>\n")),
            Value::Number(n) => body.push_str(&format!("\t<integer>{n}</integer>\n")),
        }
    }
    body.push_str("</dict>\n</plist>\n");
    body
}

enum Value {
    Text(&'static str),
    Number(u64),
}

fn send(link: &mut Link, entries: &[(&str, Value)], tag: u32) -> Result<()> {
    let body = plist(entries);
    let mut message = Vec::with_capacity(16 + body.len());
    for n in [(16 + body.len()) as u32, VERSION, PLIST, tag] {
        message.extend_from_slice(&n.to_le_bytes());
    }
    message.extend_from_slice(body.as_bytes());
    link.write_all(&message).map_err(|e| Error::Other(format!("Apple's USB service: {e}")))
}

fn answer(link: &mut Link) -> Result<String> {
    let mut head = [0u8; 16];
    link.read_exact(&mut head).map_err(|e| Error::Other(format!("Apple's USB service didn't answer: {e}")))?;
    let length = u32::from_le_bytes(head[0..4].try_into().unwrap_or_default()) as usize;
    if !(16..=4 << 20).contains(&length) {
        return Err(Error::Other("Apple's USB service answered oddly".into()));
    }
    let mut body = vec![0u8; length - 16];
    link.read_exact(&mut body).map_err(|e| Error::Other(format!("Apple's USB service: {e}")))?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn common() -> [(&'static str, Value); 2] {
    [("ClientVersionString", Value::Text("Eleonora")), ("ProgName", Value::Text("Eleonora"))]
}

/// The (key, value) pairs of a property list in the order they come, nested dictionaries
/// flattened (enough for the service's answers: each value is a string or a number).
fn pairs(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<key>") {
        rest = &rest[i + 5..];
        let Some(j) = rest.find("</key>") else { break };
        let key = rest[..j].to_string();
        rest = &rest[j + 6..];
        let after = rest.trim_start();
        let value = ["string", "integer"].iter().find_map(|t| {
            let open = format!("<{t}>");
            let close = format!("</{t}>");
            after.strip_prefix(&open).and_then(|v| v.find(&close).map(|k| v[..k].to_string()))
        });
        out.push((key, value.unwrap_or_default()));
    }
    out
}

/// The ids of the iPhones and iPads on a USB cable now (an empty list when the service isn't
/// there: no Apple software on this computer, or nothing plugged in).
pub fn devices() -> Result<Vec<u64>> {
    let mut link = open_service()?;
    let [a, b] = common();
    send(&mut link, &[("MessageType", Value::Text("ListDevices")), a, b], 1)?;
    let xml = answer(&mut link)?;
    // each device: its DeviceID first, then (in Properties) how it's connected; only USB counts
    // (a phone paired over Wi-Fi is listed too, but that's the network's job)
    let mut found = Vec::new();
    let mut current = None;
    for (key, value) in pairs(&xml) {
        match key.as_str() {
            "DeviceID" => current = value.trim().parse::<u64>().ok().or(current),
            "ConnectionType" if value == "USB" => {
                if let Some(id) = current.filter(|id| !found.contains(id)) {
                    found.push(id);
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

/// A connection to `port` on the phone `device` (the app there must be listening).
pub fn connect(device: u64, port: u16) -> Result<Link> {
    let mut link = open_service()?;
    let [a, b] = common();
    // (the port in network byte order, read as a little-endian number: as the service wants it)
    send(&mut link, &[("MessageType", Value::Text("Connect")), ("DeviceID", Value::Number(device)), ("PortNumber", Value::Number(port.swap_bytes() as u64)), a, b], 2)?;
    let xml = answer(&mut link)?;
    let number = pairs(&xml).into_iter().find(|(k, _)| k == "Number").and_then(|(_, v)| v.trim().parse::<i64>().ok());
    match number {
        Some(0) => {
            let _ = link.set_read_timeout(None);
            let _ = link.set_write_timeout(None);
            Ok(link)
        }
        // 3 = refused: nothing listening on the phone
        Some(3) => Err(Error::Other("the phone isn't waiting for this computer".into())),
        Some(n) => Err(Error::Other(format!("Apple's USB service couldn't reach the phone (error {n})"))),
        None => Err(Error::Other("Apple's USB service answered oddly".into())),
    }
}

/// A stand-in for Apple's USB service (tests): it lists one phone, on USB, and connects to
/// this computer's own `127.0.0.1:<port>` as though that were the phone.
#[cfg(test)]
pub(crate) fn stand_in() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut link = Link::Tcp(s);
                let Ok(xml) = answer(&mut link) else { return };
                let reply = |link: &mut Link, body: String| {
                    let mut m = Vec::new();
                    for n in [(16 + body.len()) as u32, VERSION, PLIST, 1] {
                        m.extend_from_slice(&n.to_le_bytes());
                    }
                    m.extend_from_slice(body.as_bytes());
                    let _ = link.write_all(&m);
                };
                if xml.contains("ListDevices") {
                    reply(&mut link, "<plist><dict><key>DeviceList</key><array><dict><key>DeviceID</key><integer>7</integer><key>MessageType</key><string>Attached</string><key>Properties</key><dict><key>ConnectionType</key><string>USB</string><key>DeviceID</key><integer>7</integer></dict></dict><dict><key>DeviceID</key><integer>9</integer><key>Properties</key><dict><key>ConnectionType</key><string>Network</string></dict></dict></array></dict></plist>".into());
                } else {
                    let pairs = pairs(&xml);
                    let port = pairs.iter().find(|(k, _)| k == "PortNumber").and_then(|(_, v)| v.parse::<u16>().ok()).unwrap_or(0).swap_bytes();
                    match TcpStream::connect(("127.0.0.1", port)) {
                        Ok(phone) => {
                            reply(&mut link, "<plist><dict><key>MessageType</key><string>Result</string><key>Number</key><integer>0</integer></dict></plist>".into());
                            #[allow(irrefutable_let_patterns)]
                            let Link::Tcp(computer) = link else { return };
                            let (mut c1, mut p1) = (computer.try_clone().unwrap(), phone.try_clone().unwrap());
                            let (mut c2, mut p2) = (computer, phone);
                            std::thread::spawn(move || {
                                let _ = std::io::copy(&mut c1, &mut p1);
                                let _ = p1.shutdown(std::net::Shutdown::Write);
                            });
                            let _ = std::io::copy(&mut p2, &mut c2);
                            let _ = c2.shutdown(std::net::Shutdown::Write);
                        }
                        Err(_) => reply(&mut link, "<plist><dict><key>MessageType</key><string>Result</string><key>Number</key><integer>3</integer></dict></plist>".into()),
                    }
                }
            });
        }
    });
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_lists_read_back() {
        let xml = plist(&[("MessageType", Value::Text("Connect")), ("PortNumber", Value::Number(47894u16.swap_bytes() as u64))]);
        let p = pairs(&xml);
        assert_eq!(p[0], ("MessageType".into(), "Connect".into()));
        assert_eq!(p[1].1.parse::<u16>().unwrap().swap_bytes(), 47894);
    }
}
