use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Bazzite,
    Fedora,
    FedoraAtomic,
    Debian,
    Arch,
    Suse,
    ReadOnly,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bazzite => "bazzite",
            Self::Fedora => "fedora",
            Self::FedoraAtomic => "fedora-atomic",
            Self::Debian => "debian",
            Self::Arch => "arch",
            Self::Suse => "suse",
            Self::ReadOnly => "readonly",
        }
    }
    pub fn target(self, efi: bool) -> &'static str {
        match self {
            Self::Bazzite if efi => "/etc/grub2-efi.cfg",
            Self::Bazzite => "/etc/grub2.cfg",
            Self::Fedora | Self::FedoraAtomic | Self::Suse => "/boot/grub2/grub.cfg",
            Self::Debian | Self::Arch => "/boot/grub/grub.cfg",
            Self::ReadOnly => "",
        }
    }
    pub fn generator(self) -> &'static str {
        match self {
            Self::Bazzite | Self::Fedora | Self::Suse => "grub2-mkconfig",
            Self::Debian | Self::Arch => "grub-mkconfig",
            Self::ReadOnly | Self::FedoraAtomic => "",
        }
    }
    pub fn theme_root(self) -> &'static str {
        match self {
            Self::Bazzite | Self::Fedora | Self::FedoraAtomic | Self::Suse => "/boot/grub2/themes",
            Self::Debian | Self::Arch => "/boot/grub/themes",
            Self::ReadOnly => "",
        }
    }
    pub fn backup_root(self) -> &'static str {
        match self {
            Self::Bazzite => "/var/lib/bazzite-grub-studio/backups",
            Self::FedoraAtomic => "/var/lib/grub-studio-universal/atomic-backups",
            _ => "/var/lib/grub-studio-universal/backups",
        }
    }
    pub fn supports_menu_edit(self) -> bool {
        matches!(self, Self::Fedora | Self::Suse | Self::Debian | Self::Arch)
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub family: Family,
    pub efi: bool,
    pub bootloader: String,
    pub writable: bool,
    pub reasons: Vec<String>,
}

pub fn parse_os_release(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        if key.is_empty() || !key.chars().all(|x| x.is_ascii_uppercase() || x == '_' || x.is_ascii_digit()) {
            continue;
        }
        let value = value.trim();
        let stripped = if value.len() >= 2 &&
            ((value.starts_with('"') && value.ends_with('"')) || (value.starts_with('\'') && value.ends_with('\''))) {
            &value[1..value.len() - 1]
        } else { value };
        out.insert(key.to_string(), stripped.replace("\\\"", "\""));
    }
    out
}

pub fn select_family(info: &BTreeMap<String, String>, bazzite_helper: bool, ostree: bool) -> Family {
    let id = info.get("ID").map(String::as_str).unwrap_or("").to_ascii_lowercase();
    let variant = info.get("VARIANT_ID").map(String::as_str).unwrap_or("").to_ascii_lowercase();
    if id == "fedora" && ostree && ["kinoite", "silverblue", "sericea", "onyx", "sway-atomic", "budgie-atomic", "cosmic-atomic"].contains(&variant.as_str())
        && info.get("VERSION_ID").and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v >= 41) { return Family::FedoraAtomic; }
    if ["silverblue", "kinoite", "sericea", "onyx", "sway-atomic", "aeon", "kalpa", "microos", "coreos"]
        .contains(&variant.as_str()) { return Family::ReadOnly; }
    if ostree && id != "bazzite" { return Family::ReadOnly; }
    if ["silverblue", "kinoite", "sericea", "onyx", "bluefin", "aurora", "steamos",
        "blendos", "vanilla", "nixos", "guix", "pop", "pop_os"].contains(&id.as_str())
        || id.starts_with("opensuse-microos") || id.starts_with("opensuse-aeon")
        || id.starts_with("opensuse-kalpa") { return Family::ReadOnly; }
    match id.as_str() {
        "bazzite" if bazzite_helper => Family::Bazzite,
        "fedora" | "nobara" | "ultramarine" | "rhel" | "centos" | "rocky" | "almalinux" => Family::Fedora,
        "ubuntu" | "debian" | "linuxmint" | "mint" | "elementary" | "zorin" | "kali" | "mx" | "neon" | "raspbian" => Family::Debian,
        "arch" | "cachyos" | "endeavouros" | "manjaro" | "garuda" | "artix" => Family::Arch,
        "suse" | "sles" => Family::Suse,
        name if name.starts_with("opensuse") => Family::Suse,
        _ => Family::ReadOnly,
    }
}

pub fn detect_bootloader(efi_output: &str) -> &'static str {
    let current = efi_output.lines().find_map(|s| s.strip_prefix("BootCurrent:"))
        .map(str::trim).unwrap_or("");
    if current.len() != 4 || !current.chars().all(|c| c.is_ascii_hexdigit()) {
        return "unknown";
    }
    for line in efi_output.lines() {
        if line.len() < 8 || !line[..4].eq_ignore_ascii_case("Boot") { continue }
        if !line[4..8].eq_ignore_ascii_case(current) { continue }
        let low = line.to_ascii_lowercase();
        if ["systemd-boot", "limine", "refind", "windows boot manager", "bootmgfw.efi",
            "linux boot manager", "sd-boot"].iter().any(|x| low.contains(x)) {
            return "other";
        }
        if ["grubx64.efi", "grub.efi", "grub2", "shimx64.efi", "shim.efi",
            "fedora", "ubuntu", "debian", "opensuse", "cachyos"].iter().any(|x| low.contains(x)) {
            return "grub";
        }
        break;
    }
    "unknown"
}

pub fn profile_from_evidence(info: &BTreeMap<String, String>, family: Family,
    efi: bool, bootloader: &str, target_exists: bool, generator_exists: bool) -> Profile {
    let mut reasons = Vec::new();
    if family == Family::ReadOnly { reasons.push("Unsupported or atomic distribution: review only".into()); }
    if family != Family::ReadOnly && !target_exists { reasons.push(format!("GRUB configuration not found: {}", family.target(efi))); }
    if family == Family::FedoraAtomic && !generator_exists { reasons.push("Static GRUB hook/BLS or required tools not verified; unlock to inspect".into()); }
    else if family != Family::ReadOnly && !generator_exists { reasons.push(format!("GRUB generator not found: {}", family.generator())); }
    if family == Family::FedoraAtomic && !efi { reasons.push("Fedora Atomic preview requires UEFI".into()); }
    if bootloader == "other" { reasons.push("Current UEFI entry uses another bootloader".into()); }
    if efi && bootloader == "unknown" {
        reasons.push("Active UEFI bootloader could not be verified as GRUB".into());
    }
    Profile {
        name: info.get("PRETTY_NAME").or(info.get("NAME")).cloned().unwrap_or_else(|| "Unknown Linux".into()),
        family, efi, bootloader: bootloader.to_owned(), writable: reasons.is_empty(), reasons,
    }
}

pub fn parse_grub_config(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        if !key.starts_with("GRUB_") || !key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            continue;
        }
        let val = value.trim();
        let val = if val.len() >= 2 &&
            ((val.starts_with('"') && val.ends_with('"')) || (val.starts_with('\'') && val.ends_with('\''))) {
            &val[1..val.len() - 1]
        } else { val };
        out.insert(key.to_string(), val.to_string());
    }
    out
}

pub fn rewrite_grub_config(original: &str, updates: &BTreeMap<&str, String>) -> String {
    let mut text = String::new();
    for line in original.lines() {
        let norm = line.trim().strip_prefix("export ").unwrap_or(line.trim()).trim();
        let key = norm.split_once('=').map(|(k, _)| k.trim()).unwrap_or("");
        if !updates.contains_key(key) { text.push_str(line); text.push('\n'); }
    }
    text.push_str("\n# GRUB Studio Universal - managed settings\n");
    for (key, value) in updates {
        if !value.is_empty() { text.push_str(&format!("{key}=\"{value}\"\n")); }
    }
    text
}

pub const ATOMIC_BEGIN: &str = "# BEGIN GRUB STUDIO ATOMIC v1";
pub const ATOMIC_END: &str = "# END GRUB STUDIO ATOMIC v1";

pub fn atomic_hook_valid(text: &str) -> bool {
    let lines: Vec<_> = text.lines().map(str::trim).collect();
    matches!((lines.iter().position(|l| *l == "source ${prefix}/user.cfg"), lines.iter().position(|l| *l == "blscfg")), (Some(a), Some(b)) if a < b)
}
pub fn atomic_theme_path(value: &str) -> bool {
    value.is_empty() || (value.starts_with("/boot/grub2/themes/") && valid_theme_path(value))
}
pub fn atomic_config(text: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    let mut managed = false;
    for line in text.lines() {
        if line == ATOMIC_BEGIN { managed = true; continue; }
        if line == ATOMIC_END { break; }
        if !managed { continue; }
        for (prefix, key) in [("set timeout=", "GRUB_TIMEOUT"), ("set timeout_style=", "GRUB_TIMEOUT_STYLE"), ("set gfxmode=", "GRUB_GFXMODE"), ("# theme-path=", "GRUB_THEME")] {
            if let Some(value) = line.strip_prefix(prefix) { values.insert(key.into(), value.into()); }
        }
    }
    values
}
pub fn atomic_settings(original: &str, timeout: &str, style: &str, gfx: &str, theme: &str, fonts: &[String]) -> Result<String, String> {
    if !valid_timeout(timeout) || !valid_style(style) || !valid_resolution(gfx) || !atomic_theme_path(theme) {
        return Err("Invalid Atomic GRUB setting (theme must be under /boot/grub2/themes)".into());
    }
    let starts = original.lines().filter(|l| *l == ATOMIC_BEGIN).count();
    let ends = original.lines().filter(|l| *l == ATOMIC_END).count();
    let prior = match (starts, ends) {
        (0, 0) => original,
        (1, 1) => {
            let start = original.find(ATOMIC_BEGIN).ok_or("Missing managed start")?;
            let end = original.find(ATOMIC_END).ok_or("Missing managed end")?;
            if end < start || !original[end + ATOMIC_END.len()..].trim().is_empty() {
                return Err("Malformed or non-final managed Atomic block; refusing to overwrite".into());
            }
            &original[..start]
        }
        _ => return Err("Ambiguous Atomic managed block; refusing to overwrite".into()),
    };
    let mut out = prior.to_string();
    if !out.is_empty() && !out.ends_with('\n') { out.push('\n'); }
    out.push_str(&format!("{ATOMIC_BEGIN}\nset timeout_style={style}\nset timeout={timeout}\nset gfxmode={gfx}\n# theme-path={theme}\n"));
    out.push_str("unset theme\n");
    if !theme.is_empty() || gfx != "auto" {
        out.push_str("insmod all_video\ninsmod gfxterm\n");
        for font in fonts {
            if !valid_simple_name(font) || !font.ends_with(".pf2") || theme.is_empty() { return Err("Invalid theme font name".into()); }
            let relative = theme.strip_prefix("/boot/grub2/").ok_or("Invalid Atomic theme")?.strip_suffix("theme.txt").ok_or("Invalid Atomic theme")?;
            out.push_str(&format!("loadfont ${{prefix}}/{relative}{font}\n"));
        }
        out.push_str("if terminal_output gfxterm; then\n");
        if !theme.is_empty() {
            let relative = theme.strip_prefix("/boot/grub2/").ok_or("Invalid Atomic theme")?;
            out.push_str(&format!("  insmod gfxmenu\n  insmod png\n  insmod jpeg\n  insmod tga\n  set theme=${{prefix}}/{relative}\n  export theme\n"));
        }
        out.push_str("fi\n");
    }
    out.push_str(ATOMIC_END);
    out.push('\n');
    Ok(out)
}

pub fn valid_timeout(value: &str) -> bool {
    value == "-1" || value.parse::<u8>().map(|n| n <= 60 && value == n.to_string()).unwrap_or(false)
}
pub fn valid_style(value: &str) -> bool {
    matches!(value, "menu" | "hidden" | "countdown")
}
pub fn valid_resolution(value: &str) -> bool {
    if value == "auto" { return true }
    let Some((w, h)) = value.split_once('x') else { return false };
    ["640", "800", "1024", "1280", "1366", "1600", "1920", "2560", "3840"].contains(&w)
        && ["480", "600", "720", "768", "800", "900", "1080", "1200", "1440", "1600", "2160"].contains(&h)
}
pub fn valid_theme_path(value: &str) -> bool {
    if value.is_empty() { return true }
    let p = Path::new(value);
    ["/boot/grub2/themes", "/boot/grub/themes", "/usr/share/grub/themes",
        "/usr/share/grub2/themes", "/etc/grub/themes", "/boot/themes"].iter().any(|root| {
        let Ok(relative) = p.strip_prefix(root) else { return false };
        let parts = relative.components().collect::<Vec<_>>();
        if !matches!(parts.len(), 2 | 3) || relative.file_name().and_then(|n| n.to_str()) != Some("theme.txt") {
            return false;
        }
        parts[..parts.len()-1].iter().all(|component| match component {
            std::path::Component::Normal(name) => name.to_str().map(valid_simple_name).unwrap_or(false),
            _ => false,
        })
    })
}
pub fn valid_simple_name(v: &str) -> bool {
    !v.is_empty() && v.len() <= 64 && v.as_bytes()[0].is_ascii_alphanumeric()
    && v.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
    && v != "." && v != ".."
}
pub fn valid_default(v: &str) -> bool {
    v == "0" || (v.starts_with("gs-") && v.len() == 15 && v[3..].bytes().all(|b| b.is_ascii_hexdigit()))
    || (!v.is_empty() && v.len() <= 130 && (v.as_bytes()[0].is_ascii_alphabetic() || v.starts_with('_'))
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'_'|b'.'|b'+'|b'-')))
}
pub fn valid_kernel_args(v: &str) -> bool {
    v.len() <= 512 && (v.is_empty() || v.split(' ').all(|t| !t.is_empty() && t.len() <= 90
        && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'_'|b'.'|b'/'|b'='|b':'|b','|b'+'|b'-'))))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub id: String,
    pub title: String,
    pub uuid: String,
    pub path: String,
    pub enabled: bool,
}
pub fn valid_entry(e: &MenuEntry) -> bool {
    if !e.id.starts_with("gs-") || e.id.len() != 15 || !e.id[3..].bytes().all(|b| b.is_ascii_hexdigit()) { return false }
    if e.title.is_empty() || e.title.len() > 140 || e.title.trim() != e.title
        || e.title.chars().any(|c| c.is_control() || "'\"$\\`{};".contains(c)) { return false }
    if e.uuid.len() < 4 || e.uuid.len() > 64 || !e.uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') { return false }
    if !e.path.starts_with("/EFI/") || !e.path.to_ascii_lowercase().ends_with(".efi") { return false }
    let parts: Vec<&str> = e.path[5..].split('/').collect();
    if !(2..=6).contains(&parts.len()) || parts.iter().any(|p| p.is_empty() || *p == "." || *p == ".."
        || !p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.'|b'_'|b'-'))) { return false }
    true
}
pub fn validate_entries(entries: &[MenuEntry]) -> Result<(), String> {
    if entries.len() > 24 { return Err("Maximum 24 custom EFI entries".into()) }
    let mut ids = HashSet::new();
    for e in entries {
        if !valid_entry(e) { return Err(format!("Invalid EFI entry: {}", e.title)); }
        if !ids.insert(&e.id) { return Err("Duplicate EFI entry identifier".into()); }
    }
    Ok(())
}
pub fn entries_to_tsv(entries: &[MenuEntry]) -> Result<String, String> {
    validate_entries(entries)?;
    let mut rows = String::new();
    for e in entries {
        rows.push_str(&format!("{}\t{}\t{}\t{}\t{}\n",
            e.id, e.title, e.uuid.to_uppercase(), e.path, u8::from(e.enabled)));
    }
    if rows.len() > 12000 { return Err("EFI entry manifest too large".into()) }
    Ok(rows)
}
pub fn entries_from_tsv(text: &str) -> Result<Vec<MenuEntry>, String> {
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with("# GRUB STUDIO ENTRIES") { continue }
        let parts: Vec<_> = line.split('\t').collect();
        if parts.len() != 5 || !matches!(parts[4], "0" | "1") { return Err("Invalid stored EFI entry".into()) }
        rows.push(MenuEntry { id: parts[0].into(), title: parts[1].into(), uuid: parts[2].into(),
            path: parts[3].into(), enabled: parts[4] == "1" });
    }
    validate_entries(&rows)?;
    Ok(rows)
}
pub fn render_grub_entries(entries: &[MenuEntry]) -> Result<String, String> {
    validate_entries(entries)?;
    let mut s = "#!/bin/sh\nexec tail -n +4 \"$0\"\n# GRUB STUDIO MANAGED v1\n".to_string();
    for e in entries.iter().filter(|e| e.enabled) {
        s.push_str(&format!("\nmenuentry '{}' --id={} {{\n  insmod part_gpt\n  insmod fat\n  search --no-floppy --fs-uuid --set=root {}\n  chainloader {}\n}}\n",
            e.title, e.id, e.uuid, e.path));
    }
    Ok(s)
}
pub fn hex_encode(text: &str) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(text.len() * 2);
    for b in text.bytes() { out.push(DIGITS[(b >> 4) as usize] as char); out.push(DIGITS[(b & 15) as usize] as char); }
    out
}
pub fn hex_decode(text: &str) -> Result<String, String> {
    if text.len() > 24000 || text.len() % 2 != 0 { return Err("Invalid encoded manifest length".into()) }
    fn digit(b: u8) -> Option<u8> {
        match b { b'0'..=b'9' => Some(b-b'0'), b'a'..=b'f' => Some(b-b'a'+10), _ => None }
    }
    let mut bytes = Vec::with_capacity(text.len()/2);
    for part in text.as_bytes().chunks_exact(2) {
        bytes.push((digit(part[0]).ok_or("Invalid hex")? << 4) | digit(part[1]).ok_or("Invalid hex")?);
    }
    String::from_utf8(bytes).map_err(|_| "Invalid UTF-8 manifest".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distro_profiles_are_conservative() {
        let release = parse_os_release("ID=bazzite\nPRETTY_NAME=\"Bazzite Linux\"\n");
        assert_eq!(select_family(&release, true, true), Family::Bazzite);
        assert_eq!(select_family(&release, false, true), Family::ReadOnly);
        assert_eq!(select_family(&parse_os_release("ID=cachyos"), false, false), Family::Arch);
        assert_eq!(select_family(&parse_os_release("ID=ubuntu"), false, false), Family::Debian);
        assert_eq!(select_family(&parse_os_release("ID=fedora\nVARIANT_ID=kinoite"), false, true), Family::ReadOnly);
        assert_eq!(select_family(&parse_os_release("ID=fedora\nVARIANT_ID=kinoite\nVERSION_ID=45"), false, true), Family::FedoraAtomic);
        assert!(!profile_from_evidence(&release, Family::FedoraAtomic, true, "grub", true, false).writable);
        assert!(!profile_from_evidence(&release, Family::Bazzite, true, "unknown", true, true).writable);
    }
    #[test]
    fn atomic_managed_settings_are_isolated() {
        let cfg = atomic_settings("# user settings\n", "10", "menu", "auto", "/boot/grub2/themes/legion/theme.txt", &["font.pf2".into()]).unwrap();
        assert!(cfg.contains("set theme=${prefix}/themes/legion/theme.txt"));
        assert_eq!(atomic_config(&cfg)["GRUB_TIMEOUT"], "10");
        let next = atomic_settings(&cfg, "5", "menu", "auto", "", &[]).unwrap();
        assert!(next.starts_with("# user settings\n"));
        assert_eq!(next.matches(ATOMIC_BEGIN).count(), 1);
        assert!(next.contains("unset theme"));
        assert!(atomic_settings(&cfg, "5", "menu", "auto", "/usr/share/grub/themes/a/theme.txt", &[]).is_err());
        assert!(atomic_settings(&format!("{cfg}set default=1\n"), "5", "menu", "auto", "", &[]).is_err());
        assert!(atomic_hook_valid("source ${prefix}/user.cfg\nblscfg\n"));
        assert!(!atomic_hook_valid("blscfg\nsource ${prefix}/user.cfg\n"));
    }
    #[test]
    fn bootloader_detection() {
        assert_eq!(detect_bootloader("BootCurrent: 0003\nBoot0003* Limine EFI"), "other");
        assert_eq!(detect_bootloader("BootCurrent: 0004\nBoot0004* Fedora /EFI/fedora/shimx64.efi"), "grub");
        assert_eq!(detect_bootloader("Boot0004* Windows Boot Manager"), "unknown");
    }
    #[test]
    fn config_never_executes_shell() {
        let map = parse_grub_config("GRUB_TIMEOUT=\"5\"\nGRUB_THEME=\"/boot/grub/themes/legion/theme.txt\"\nGRUB_BAD=$(touch /tmp/no)\n");
        assert_eq!(map["GRUB_TIMEOUT"], "5");
        let mut updates = BTreeMap::new();
        updates.insert("GRUB_TIMEOUT", "8".to_string());
        let rewritten = rewrite_grub_config("GRUB_TIMEOUT=3\n# keep\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\n", &updates);
        assert!(rewritten.contains("# keep"));
        assert!(rewritten.contains("GRUB_CMDLINE_LINUX_DEFAULT"));
        assert_eq!(parse_grub_config(&rewritten)["GRUB_TIMEOUT"], "8");
    }
    #[test]
    fn validates_settings() {
        assert!(valid_timeout("-1") && valid_timeout("0") && valid_timeout("60"));
        assert!(!valid_timeout("61") && !valid_timeout("05"));
        assert!(valid_theme_path("/boot/grub2/themes/legion/theme.txt"));
        assert!(valid_theme_path("/boot/grub2/themes/legion/legion/theme.txt"));
        assert!(!valid_theme_path("/tmp/a/theme.txt"));
        assert!(!valid_theme_path("/boot/grub/themes/../theme.txt"));
        assert!(!valid_theme_path("/boot/grub/themes/legion/a/b/theme.txt"));
        assert!(valid_kernel_args("quiet splash iommu=pt"));
        assert!(!valid_kernel_args("quiet;reboot"));
        assert!(valid_default("gs-0123456789ab"));
    }
    #[test]
    fn roundtrip_efi_menu() {
        let e = MenuEntry {id:"gs-0123456789ab".into(), title:"Windows 11".into(),
            uuid:"ABCD-1234".into(), path:"/EFI/Microsoft/Boot/bootmgfw.efi".into(), enabled:true};
        let rows = vec![e.clone()];
        let encoded = hex_encode(&entries_to_tsv(&rows).unwrap());
        assert_eq!(entries_from_tsv(&hex_decode(&encoded).unwrap()).unwrap(), rows);
        assert!(render_grub_entries(&rows).unwrap().contains("chainloader /EFI/Microsoft/Boot/bootmgfw.efi"));
        let mut bad = e;
        bad.title = "danger' ; reboot".into();
        assert!(!valid_entry(&bad));
        bad.title = "Windows 11".into();
        bad.path = "/EFI/Microsoft/../Boot/bootmgfw.efi".into();
        assert!(!valid_entry(&bad));
        bad.path = "/EFI/./Boot/bootmgfw.efi".into();
        assert!(!valid_entry(&bad));
    }
}
