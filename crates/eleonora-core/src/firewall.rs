//! Letting phones on this network reach `eleonora-web` through the computer's firewall
//! (Settings ▸ Web access). Windows: Eleonora's own Windows Firewall rule, changed through an
//! elevated `netsh` (Windows asks the user). The Mac's application firewall asks by itself the
//! first time `eleonora-web` accepts a connection, and Linux distributions differ (ufw, firewalld,
//! or none), so there Eleonora only explains (`supported` false). Platform code lives only here
//! (2026-10-14 review: this code once kept the window from compiling on the Mac and Linux).

use serde::Serialize;

/// The Windows Firewall rule that lets phones on this network reach `eleonora-web`.
#[cfg(windows)]
const FIREWALL_RULE: &str = "Eleonora web access";
/// The rule's names before 2.0.0 (removed whenever the rule is changed).
#[cfg(windows)]
const OLD_FIREWALL_RULES: [&str; 2] = ["Eudora web access", "Eudora 27 web access"];

#[derive(Serialize)]
pub struct FirewallStatus {
    /// Eleonora can change this computer's firewall (Windows).
    pub supported: bool,
    /// The rule exists and is on.
    pub allowed: bool,
    /// The port it opens, as the firewall lists it.
    pub ports: String,
    /// For the tooltip: which networks, and who may connect; or, where Eleonora can't change the
    /// firewall, what to do instead.
    pub detail: String,
}

/// Runs `netsh` with no window (reading rules needs no administrator rights).
#[cfg(windows)]
fn netsh(args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("netsh").args(args).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether Eleonora's firewall rule is there, and for which port.
#[cfg(windows)]
pub fn status() -> Result<FirewallStatus, String> {
    let out = netsh(&["advfirewall", "firewall", "show", "rule", &format!("name={FIREWALL_RULE}"), "verbose"])?;
    let field = |name: &str| out.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_string())).unwrap_or_default();
    let allowed = out.contains(FIREWALL_RULE) && field("Enabled:").eq_ignore_ascii_case("yes");
    Ok(FirewallStatus {
        supported: true,
        allowed,
        ports: if allowed { field("LocalPort:") } else { String::new() },
        detail: if allowed { format!("{} networks, from {}", field("Profiles:"), field("RemoteIP:")) } else { String::new() },
    })
}

/// Allows inbound connections to `port` from this local network on Private networks (or,
/// with `allow` false, removes the rule). Changing the firewall needs administrator rights:
/// Windows asks the user (UAC), and nothing changes unless they approve.
#[cfg(windows)]
pub fn set(port: u16, allow: bool) -> Result<FirewallStatus, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if allow && port == 0 {
        return Err("choose a port".into());
    }
    let rule = format!("name=\"{FIREWALL_RULE}\"");
    // (an old rule always goes first, so a changed port replaces it)
    let mut commands = vec![format!("netsh advfirewall firewall delete rule {rule}")];
    commands.extend(OLD_FIREWALL_RULES.iter().map(|old| format!("netsh advfirewall firewall delete rule name=\"{old}\"")));
    if allow {
        commands.push(format!(
            "netsh advfirewall firewall add rule {rule} dir=in action=allow protocol=TCP localport={port} profile=private remoteip=localsubnet description=\"Lets phones and computers on this network reach Eleonora on the web (eleonora-web). Made in Eleonora's Settings.\""
        ));
    }
    let script = commands.join(" & ");
    // an elevated cmd.exe (Windows shows its permission prompt); -Wait so the status read
    // afterwards is current
    let arguments = format!("'/c {}'", script.replace('\'', "''"));
    let done = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("try {{ Start-Process cmd.exe -Verb RunAs -WindowStyle Hidden -Wait -ArgumentList {arguments} -ErrorAction Stop }} catch {{ exit 1 }}")])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if !done.success() {
        return Err("Windows didn't make the change: the permission prompt was declined".into());
    }
    status()
}

#[cfg(not(windows))]
fn elsewhere() -> String {
    if cfg!(target_os = "macos") {
        "The Mac asks by itself (“Accept incoming network connections?”) the first time eleonora-web is reached from another device: choose Allow. System Settings ▸ Network ▸ Firewall ▸ Options lists it afterwards.".into()
    } else {
        "If this computer runs a firewall (ufw, firewalld…), open eleonora-web's port for the local network there, e.g. `sudo ufw allow from 192.168.0.0/16 to any port 443 proto tcp`.".into()
    }
}

#[cfg(not(windows))]
pub fn status() -> Result<FirewallStatus, String> {
    Ok(FirewallStatus { supported: false, allowed: false, ports: String::new(), detail: elsewhere() })
}

#[cfg(not(windows))]
pub fn set(_port: u16, _allow: bool) -> Result<FirewallStatus, String> {
    Err(elsewhere())
}

// ------------------------------------------------------------------ Copy to a Phone

/// The temporary rule that lets a phone on this network reach Copy to a Phone.
#[cfg(windows)]
const PHONE_RULE: &str = "Eleonora Copy to a Phone (temporary)";

/// Runs a PowerShell script with no window; its output.
#[cfg(windows)]
fn powershell(script: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded(script)])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A script as PowerShell's -EncodedCommand takes it (base64 of UTF-16LE).
#[cfg(windows)]
fn encoded(script: &str) -> String {
    use base64::Engine as _;
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A PowerShell string literal.
#[cfg(windows)]
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The marker file that keeps the firewall open while it's there (this process's).
#[cfg(windows)]
fn phone_marker() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("eleonora-phone-firewall-{}.open", std::process::id()))
}

/// Whether a phone could reach this program through the firewall: "off" (no firewall on),
/// "allowed" (a rule lets this program in on every network), "blocked" (a rule blocks it, as
/// Windows makes when its own question was answered Cancel), "closed" (nothing lets it in), or
/// "unsupported" (the Mac asks by itself; Linux: the user's own firewall).
pub fn phone_state() -> String {
    #[cfg(windows)]
    {
        let Ok(exe) = std::env::current_exe() else { return "closed".into() };
        let script = format!(
            r#"$p = {}
if (-not (Get-NetFirewallProfile | Where-Object Enabled)) {{ 'off'; exit }}
$r = @(Get-NetFirewallApplicationFilter -Program $p -ErrorAction SilentlyContinue | Get-NetFirewallRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Enabled -eq 'True' -and $_.Direction -eq 'Inbound' }})
if ($r | Where-Object Action -eq 'Block') {{ 'blocked' }} elseif ($r | Where-Object {{ $_.Action -eq 'Allow' -and "$($_.Profile)" -eq 'Any' }}) {{ 'allowed' }} else {{ 'closed' }}"#,
            quoted(&exe.display().to_string())
        );
        match powershell(&script) {
            Ok(s) if ["off", "allowed", "blocked", "closed"].contains(&s.as_str()) => s,
            _ => "closed".into(),
        }
    }
    #[cfg(not(windows))]
    {
        "unsupported".into()
    }
}

/// Opens the firewall for this program while Copy to a Phone runs: one elevated helper (Windows
/// asks the user once) adds an inbound rule for this program from the local network on every
/// network profile (phones' hotspots and USB tethering are often "Public"), switches off any
/// rule blocking this program for the time being, and then waits: when `phone_close` removes
/// the marker, or this program ends (even by a crash), it removes the rule and switches those
/// rules back on. Returns once the rule is in place.
pub fn phone_open() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let marker = phone_marker();
        let ready = marker.with_extension("ready");
        let _ = std::fs::remove_file(&ready);
        std::fs::write(&marker, b"open").map_err(|e| format!("{}: {e}", marker.display()))?;
        let helper = format!(
            r#"$ErrorActionPreference = 'Stop'
$name = {rule}; $p = {exe}; $marker = {marker}; $ready = {ready}; $owner = {owner}
Remove-NetFirewallRule -DisplayName $name -ErrorAction SilentlyContinue
New-NetFirewallRule -DisplayName $name -Description 'Lets a phone on this network reach Eleonora while Copy to a Phone runs. Eleonora removes it when the copy ends.' -Direction Inbound -Action Allow -Protocol TCP -Program $p -RemoteAddress LocalSubnet -Profile Any | Out-Null
$blocked = @(Get-NetFirewallApplicationFilter -Program $p -ErrorAction SilentlyContinue | Get-NetFirewallRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Enabled -eq 'True' -and $_.Direction -eq 'Inbound' -and $_.Action -eq 'Block' }})
if ($blocked) {{ $blocked | Disable-NetFirewallRule }}
Set-Content -Path $ready -Value 'open'
try {{ while ((Get-Process -Id $owner -ErrorAction SilentlyContinue) -and (Test-Path $marker)) {{ Start-Sleep -Seconds 2 }} }}
finally {{
  Remove-NetFirewallRule -DisplayName $name -ErrorAction SilentlyContinue
  if ($blocked) {{ $blocked | Enable-NetFirewallRule -ErrorAction SilentlyContinue }}
  Remove-Item $ready, $marker -ErrorAction SilentlyContinue
}}"#,
            rule = quoted(PHONE_RULE),
            exe = quoted(&exe.display().to_string()),
            marker = quoted(&marker.display().to_string()),
            ready = quoted(&ready.display().to_string()),
            owner = std::process::id(),
        );
        let start = format!(
            "try {{ Start-Process powershell -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile -NonInteractive -EncodedCommand {}' -ErrorAction Stop }} catch {{ exit 1 }}",
            encoded(&helper)
        );
        let started = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded(&start)])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|e| e.to_string())?;
        if !started.success() {
            let _ = std::fs::remove_file(&marker);
            return Err("Windows didn't open the firewall: the permission prompt was declined".into());
        }
        // (the helper says when the rule is in)
        for _ in 0..60 {
            if ready.exists() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        phone_close();
        Err("Windows didn't open the firewall in time".into())
    }
    #[cfg(not(windows))]
    {
        Err(elsewhere())
    }
}

/// Closes what `phone_open` opened (its helper removes the rule within seconds). Does nothing
/// when nothing was opened.
pub fn phone_close() {
    #[cfg(windows)]
    {
        let _ = std::fs::remove_file(phone_marker());
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn scripts_are_encoded_as_powershell_takes_them() {
        use base64::Engine as _;
        let e = super::encoded("'a'");
        let bytes = base64::engine::general_purpose::STANDARD.decode(e).unwrap();
        assert_eq!(bytes, vec![39, 0, 97, 0, 39, 0]);
        assert_eq!(super::quoted("C:\\Ann's\\x.exe"), "'C:\\Ann''s\\x.exe'");
        assert!(["off", "allowed", "blocked", "closed"].contains(&super::phone_state().as_str()));
    }
}
