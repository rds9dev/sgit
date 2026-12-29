use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const REPO: &str = "rds9dev/sgit";
/// Release asset for an OS/architecture pair, matching the
/// release workflow matrix. None = no prebuilt binary.
pub fn asset_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("sgit-x86_64-unknown-linux-musl.tar.gz"),
        ("linux", "aarch64") => Some("sgit-aarch64-unknown-linux-musl.tar.gz"),
        ("macos", "x86_64") => Some("sgit-x86_64-apple-darwin.tar.gz"),
        ("macos", "aarch64") => Some("sgit-aarch64-apple-darwin.tar.gz"),
        ("windows", "x86_64") => Some("sgit-x86_64-pc-windows-msvc.tar.gz"),
        _ => None,
    }
}

fn asset() -> Result<&'static str, String> {
    asset_for(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
        format!(
            "no prebuilt release for {} {} (supported: linux x86_64/aarch64, macos x86_64/aarch64, windows x86_64)",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })
}

fn binary_name() -> &'static str {
    if cfg!(windows) { "sgit.exe" } else { "sgit" }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u64, pub u64, pub u64, pub String);

pub fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
    // Build metadata (+...) is validated but ignored for
    // ordering, per semver.
    let (s, build) = match s.split_once('+') {
        Some((v, b)) => (v, Some(b)),
        None => (s, None),
    };
    if let Some(build) = build {
        if build.is_empty()
            || !build
                .split('.')
                .all(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        {
            return None;
        }
    }
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, p.to_string()),
        Some(_) => return None,
        None => (s, String::new()),
    };
    // Prerelease identifiers: [0-9A-Za-z-], dot-separated, no
    // empty identifier, numeric ones without leading zeros.
    // Anything else (/, ?, #, control chars) is rejected here
    // so it can never reach a URL or the terminal.
    if !pre.is_empty()
        && !pre.split('.').all(|id| {
            !id.is_empty()
                && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !(id.len() > 1
                    && id.starts_with('0')
                    && id.chars().all(|c| c.is_ascii_digit()))
        })
    {
        return None;
    }
    let mut it = core.split('.');
    let mut parts = [0u64; 3];
    for slot in &mut parts {
        let part = it.next()?;
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    if it.next().is_some() {
        return None;
    }
    Some(Version(parts[0], parts[1], parts[2], pre))
}

/// Semver prerelease ordering: dot-separated identifiers,
/// numeric ones compared numerically and ranking below
/// alphanumeric ones, shorter lists below longer ones.
fn prerelease_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let xn = x.chars().all(|c| c.is_ascii_digit());
                let yn = y.chars().all(|c| c.is_ascii_digit());
                let ord = match (xn, yn) {
                    (true, true) => x
                        .parse::<u64>()
                        .unwrap_or(u64::MAX)
                        .cmp(&y.parse::<u64>().unwrap_or(u64::MAX)),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

impl Version {
    pub fn newer_than(&self, other: &Version) -> bool {
        if (self.0, self.1, self.2) != (other.0, other.1, other.2) {
            return (self.0, self.1, self.2) > (other.0, other.1, other.2);
        }
        // A release outranks its own prereleases.
        match (self.3.is_empty(), other.3.is_empty()) {
            (true, false) => true,
            (false, true) => false,
            (true, true) => false,
            (false, false) => {
                prerelease_cmp(&self.3, &other.3) == std::cmp::Ordering::Greater
            }
        }
    }
}

pub fn current() -> Version {
    parse_version(env!("CARGO_PKG_VERSION")).unwrap_or(Version(0, 0, 0, String::new()))
}

fn curl(url: &str, max_secs: u32) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "--connect-timeout",
            "10",
            "--max-time",
            &max_secs.to_string(),
            "-H",
            "User-Agent: sgit",
            url,
        ])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn parse_tag_url(url: &str) -> Option<String> {
    // Exact host + repository path: a redirect anywhere else
    // (even https) is not a sgit release.
    let tag = url
        .trim()
        .strip_prefix(&format!("https://github.com/{REPO}/releases/tag/"))?;
    if tag.is_empty()
        || tag.chars().any(|c| matches!(c, '/' | '?' | '#') || c.is_control())
    {
        return None;
    }
    parse_version(tag)?;
    Some(tag.to_string())
}

// The releases/latest redirect, not the API: no token needed and
// no API rate limit.
pub fn latest_tag() -> Result<String, String> {
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "-o",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
            "-w",
            "%{url_effective}",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            &format!("https://github.com/{REPO}/releases/latest"),
        ])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    parse_tag_url(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "could not parse latest release".to_string())
}

pub fn expected_hash(sums: &str, asset: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for line in sums.lines() {
        // Malformed lines are skipped, never abort the search:
        // one blank line must not hide the real entry.
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        if name.trim_start_matches('*') == asset
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            let hash = hash.to_ascii_lowercase();
            match &found {
                // Duplicate entries that disagree: refuse.
                Some(prev) if *prev != hash => return None,
                _ => found = Some(hash),
            }
        }
    }
    found
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

fn temp_dir() -> Result<PathBuf, String> {
    for attempt in 0..16 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "sgit-update-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("cannot create temp dir".to_string())
}

fn check_members(listing: &str, verbose: &str) -> Result<(), String> {
    // The name listing and the type listing must describe the
    // same members, with no duplicates hiding between them.
    let names: Vec<&str> = listing.lines().collect();
    if names.len() != verbose.lines().count() {
        return Err("archive listing mismatch".to_string());
    }
    let mut seen: Vec<&str> = Vec::new();
    for member in &names {
        if seen.contains(member) {
            return Err(format!("duplicate file in archive: {member}"));
        }
        seen.push(member);
    }
    for member in listing.lines() {
        match member {
            "sgit" | "./sgit" | "sgit.exe" | "./sgit.exe" | "README.md" | "./README.md" | "README_JP.md"
            | "./README_JP.md" | "LICENSE" | "./LICENSE" | "." | "./" => {}
            other => return Err(format!("unexpected file in archive: {other}")),
        }
    }
    for line in verbose.lines() {
        if !(line.starts_with('-') || line.starts_with('d')) {
            return Err(format!("non-regular file in archive: {line}"));
        }
    }
    Ok(())
}

fn extract_binary(archive: &Path, dir: &Path) -> Result<PathBuf, String> {
    let list = Command::new("tar")
        .arg("-tzf")
        .arg(archive)
        .output()
        .map_err(|e| format!("tar: {e}"))?;
    if !list.status.success() {
        return Err("could not read archive".to_string());
    }
    let verbose = Command::new("tar")
        .arg("-tvzf")
        .arg(archive)
        .output()
        .map_err(|e| format!("tar: {e}"))?;
    if !verbose.status.success() {
        return Err("could not read archive".to_string());
    }
    check_members(
        &String::from_utf8_lossy(&list.stdout),
        &String::from_utf8_lossy(&verbose.stdout),
    )?;
    let extract = dir.join("extract");
    std::fs::create_dir(&extract).map_err(|e| e.to_string())?;
    let out = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&extract)
        .output()
        .map_err(|e| format!("tar: {e}"))?;
    if !out.status.success() {
        return Err("could not extract archive".to_string());
    }
    let binary = extract.join(binary_name());
    let meta = std::fs::symlink_metadata(&binary).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("archive has no sgit binary".to_string());
    }
    Ok(binary)
}

fn replace_exe(new_binary: &Path, exe: &Path) -> Result<(), String> {
    let dir = exe
        .parent()
        .ok_or_else(|| "cannot find install directory".to_string())?;
    let mut staging = None;
    for attempt in 0..16 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = dir.join(format!(".sgit.tmp.{}-{nanos}-{attempt}", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o755);
        }
        match options.open(&path) {
            Ok(mut file) => {
                let bytes = std::fs::read(new_binary).map_err(|e| e.to_string())?;
                file.write_all(&bytes).map_err(|e| e.to_string())?;
                file.sync_all().map_err(|e| e.to_string())?;
                staging = Some(path);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let staging = staging.ok_or_else(|| "cannot create staging file".to_string())?;
    // Windows cannot rename over a running executable: move the
    // current one aside first, then move the new one in.
    #[cfg(windows)]
    {
        let old = dir.join(format!(".sgit.old.{}", std::process::id()));
        let _ = std::fs::remove_file(&old);
        if let Err(e) = std::fs::rename(exe, &old) {
            let _ = std::fs::remove_file(&staging);
            return Err(format!("cannot replace {}: {e}", exe.display()));
        }
        return match std::fs::rename(&staging, exe) {
            Ok(()) => {
                let _ = std::fs::remove_file(&old);
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::rename(&old, exe);
                let _ = std::fs::remove_file(&staging);
                Err(format!("cannot replace {}: {e}", exe.display()))
            }
        };
    }
    #[cfg(not(windows))]
    std::fs::rename(&staging, exe).map_err(|e| {
        let _ = std::fs::remove_file(&staging);
        format!("cannot replace {}: {e}", exe.display())
    })
}

pub enum Outcome {
    UpToDate { latest: String },
    Updated { from: String, to: String },
}

pub fn run(requested: Option<&str>) -> Result<Outcome, String> {
    let asset = asset()?;
    let tag = match requested {
        Some(v) => {
            let tag = if v.starts_with('v') {
                v.to_string()
            } else {
                format!("v{v}")
            };
            if parse_version(&tag).is_none() {
                return Err(format!("invalid version: {v}"));
            }
            tag
        }
        None => latest_tag()?,
    };
    let latest = parse_version(&tag).ok_or_else(|| format!("invalid version: {tag}"))?;
    if requested.is_none() && !latest.newer_than(&current()) {
        return Ok(Outcome::UpToDate { latest: tag });
    }
    let base = format!("https://github.com/{REPO}/releases/download/{tag}");
    let sums = curl(&format!("{base}/SHA256SUMS"), 60)?;
    let expected = expected_hash(&String::from_utf8_lossy(&sums), asset)
        .ok_or_else(|| "SHA256SUMS has no entry for the asset".to_string())?;
    let archive_bytes = curl(&format!("{base}/{asset}"), 180)?;
    if sha256_hex(&archive_bytes) != expected {
        return Err("checksum mismatch; not installing".to_string());
    }
    let dir = temp_dir()?;
    let result = (|| {
        let archive = dir.join(asset);
        std::fs::write(&archive, &archive_bytes).map_err(|e| e.to_string())?;
        let binary = extract_binary(&archive, &dir)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        replace_exe(&binary, &exe)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result?;
    Ok(Outcome::Updated {
        from: env!("CARGO_PKG_VERSION").to_string(),
        to: tag,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(parse_version("v0.3.0").unwrap().newer_than(&parse_version("0.2.0").unwrap()));
        assert!(!parse_version("v0.2.0").unwrap().newer_than(&parse_version("0.3.0").unwrap()));
        assert!(parse_version("v1.0.0").unwrap().newer_than(&parse_version("1.0.0-beta").unwrap()));
        assert_eq!(parse_version("v1.2"), None);
        assert_eq!(parse_version("latest"), None);
    }

    #[test]
    fn tag_and_sums() {
        assert_eq!(
            parse_tag_url("https://github.com/rds9dev/sgit/releases/tag/v0.3.0"),
            Some("v0.3.0".to_string())
        );
        assert_eq!(parse_tag_url("https://github.com/rds9dev/sgit/releases"), None);
        let hash = "a".repeat(64);
        assert_eq!(
            expected_hash(&format!("{hash}  sgit-x86_64-unknown-linux-musl.tar.gz\n"), "sgit-x86_64-unknown-linux-musl.tar.gz"),
            Some(hash)
        );
        assert_eq!(expected_hash("nope  other\n", "sgit-x86_64-unknown-linux-musl.tar.gz"), None);
    }

    #[test]
    fn assets_per_platform() {
        assert_eq!(asset_for("linux", "x86_64"), Some("sgit-x86_64-unknown-linux-musl.tar.gz"));
        assert_eq!(asset_for("linux", "aarch64"), Some("sgit-aarch64-unknown-linux-musl.tar.gz"));
        assert_eq!(asset_for("macos", "aarch64"), Some("sgit-aarch64-apple-darwin.tar.gz"));
        assert_eq!(asset_for("macos", "x86_64"), Some("sgit-x86_64-apple-darwin.tar.gz"));
        assert_eq!(asset_for("windows", "x86_64"), Some("sgit-x86_64-pc-windows-msvc.tar.gz"));
        assert_eq!(asset_for("windows", "aarch64"), None);
        assert_eq!(asset_for("freebsd", "x86_64"), None);
        assert!(check_members("sgit.exe\nREADME.md\n", "-rwxr-xr-x sgit.exe\n-rw-r--r-- README.md\n").is_ok());
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn prerelease_ordering_and_validation() {
        let v = |s: &str| parse_version(s).unwrap();
        assert!(v("2.0.0-rc.10").newer_than(&v("2.0.0-rc.2")));
        assert!(!v("2.0.0-rc.2").newer_than(&v("2.0.0-rc.10")));
        assert!(v("1.0.0-alpha.1").newer_than(&v("1.0.0-alpha")));
        assert!(v("1.0.0-alpha.beta").newer_than(&v("1.0.0-alpha.1")));
        assert!(v("1.0.0-beta").newer_than(&v("1.0.0-alpha.beta")));
        assert!(v("1.0.0").newer_than(&v("1.0.0-rc.99")));
        assert!(!v("1.0.0").newer_than(&v("1.0.0")));
        for bad in [
            "1.0.0-rc/1",
            "1.0.0-rc?x",
            "1.0.0-rc#x",
            "1.0.0-",
            "1.0.0-rc..1",
            "1.0.0-01",
            "1.2.3abc",
            "+1.2.3",
            "1.2.x",
        ] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!(parse_version("v1.0.0+build.1").is_some());
    }

    #[test]
    fn tag_url_and_sums_hardening() {
        assert_eq!(parse_tag_url("https://evil.example/tag/v1.2.3"), None);
        assert_eq!(
            parse_tag_url("https://github.com/other/sgit/releases/tag/v1.2.3"),
            None
        );
        assert_eq!(
            parse_tag_url("https://github.com/rds9dev/sgit/releases/tag/v1.2.3/extra"),
            None
        );
        let hash = "b".repeat(64);
        // Blank/malformed lines before the entry are skipped.
        assert_eq!(
            expected_hash(
                &format!("\nmalformed\n{hash}  asset.tar.gz\n"),
                "asset.tar.gz"
            ),
            Some(hash.clone())
        );
        // Conflicting duplicates are refused.
        assert_eq!(
            expected_hash(
                &format!("{hash}  asset.tar.gz\n{}  asset.tar.gz\n", "c".repeat(64)),
                "asset.tar.gz"
            ),
            None
        );
        // Mismatched/duplicate archive listings are refused.
        assert!(check_members("sgit\nsgit\n", "-rwx sgit\n-rwx sgit\n").is_err());
        assert!(check_members("sgit\n", "-rwx sgit\n-rw- README.md\n").is_err());
    }

    #[test]
    fn archive_members() {
        assert!(check_members("sgit\nREADME.md\n", "-rwxr-xr-x sgit\n-rw-r--r-- README.md\n").is_ok());
        assert!(check_members("../evil\n", "-rw-r--r-- x\n").is_err());
        assert!(check_members("sgit\n", "lrwxrwxrwx sgit -> /etc/passwd\n").is_err());
    }
}
