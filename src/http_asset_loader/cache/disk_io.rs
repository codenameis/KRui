//! Secure disk cache file opening, atomic writes, and directory permission checks.

use super::{random_hex_suffix, MAX_CREATE_ATTEMPTS};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

pub(in crate::http_asset_loader) fn open_verified_cache_file(
    path: &Path,
) -> Option<(std::fs::File, u64)> {
    verify_private_cache_dir(path.parent()?).ok()?;
    let sm = std::fs::symlink_metadata(path).ok()?;
    if sm.file_type().is_symlink() || !sm.is_file() || is_reparse_point(&sm) {
        return None;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(unix_open_flags()?);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path).ok()?;
    let fm = file.metadata().ok()?;
    if !fm.is_file() || is_reparse_point(&fm) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = current_effective_uid()?;
        if fm.uid() != uid || (fm.dev(), fm.ino()) != (sm.dev(), sm.ino()) {
            return None;
        }
    }
    Some((file, fm.len()))
}

#[cfg(unix)]
fn unix_open_flags() -> Option<i32> {
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "riscv32"
        )
    ))]
    {
        Some(0o400000 | 0o4000)
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        any(target_arch = "aarch64", target_arch = "arm")
    ))]
    {
        Some(0o100000 | 0o4000)
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        Some(0x0100 | 0x0004)
    }
    #[cfg(not(any(
        all(
            any(target_os = "linux", target_os = "android"),
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64",
                target_arch = "riscv32",
                target_arch = "aarch64",
                target_arch = "arm"
            )
        ),
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        None
    }
}

#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

#[cfg(any(unix, test))]
pub(in crate::http_asset_loader) fn parse_proc_effective_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().nth(1))
        .and_then(|euid| euid.parse::<u32>().ok())
}

#[cfg(unix)]
fn current_effective_uid() -> Option<u32> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    static CACHED_UID: AtomicU64 = AtomicU64::new(0);
    let cached = CACHED_UID.load(Ordering::Relaxed);
    if cached != 0 {
        return u32::try_from(cached - 1).ok();
    }
    let resolved = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| parse_proc_effective_uid(&s))
        .or_else(|| {
            for _ in 0..MAX_CREATE_ATTEMPTS {
                let probe =
                    std::env::temp_dir().join(format!("krui-uid-probe-{}", random_hex_suffix()));
                match std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&probe)
                {
                    Ok(file) => {
                        let uid = file.metadata().ok().map(|m| m.uid());
                        drop(file);
                        drop(std::fs::remove_file(&probe));
                        return uid;
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                    Err(_) => return None,
                }
            }
            None
        });
    if let Some(uid) = resolved {
        CACHED_UID.store(u64::from(uid) + 1, Ordering::Relaxed);
    }
    resolved
}

pub(in crate::http_asset_loader) fn write_cache_file_atomic(
    path: &Path,
    bytes: &[u8],
) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        ensure_private_cache_dir(parent)?;
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("asset");
    let (tmp_path, mut file) = create_unique_tmp_file(path, stem)?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        return Err(cleanup_tmp_with_err("write", &tmp_path, &tmp_path, err));
    }
    drop(file);
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        return Err(cleanup_tmp_with_err("rename", path, &tmp_path, err));
    }
    Ok(())
}

fn create_unique_tmp_file(path: &Path, stem: &str) -> Result<(PathBuf, std::fs::File), String> {
    let mut last_err = None;
    for _ in 0..MAX_CREATE_ATTEMPTS {
        let tmp_path = path.with_file_name(format!(
            "{stem}.{}.{}.tmp",
            std::process::id(),
            random_hex_suffix()
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp_path) {
            Ok(file) => return Ok((tmp_path, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => last_err = Some(err),
            Err(err) => {
                return Err(format!(
                    "Failed creating HTTP asset cache temp `{}`: {err}",
                    tmp_path.display()
                ));
            }
        }
    }
    Err(format!(
        "Failed creating unique HTTP asset cache temp near `{}`: {}",
        path.display(),
        last_err.map_or_else(|| "exhausted retries".to_string(), |e| e.to_string())
    ))
}

#[cfg(unix)]
pub(in crate::http_asset_loader) fn verify_private_cache_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("Failed inspecting HTTP cache dir `{}`: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "HTTP cache dir `{}` is not a real directory",
            dir.display()
        ));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "HTTP cache dir `{}` has insecure permissions {mode:o}",
            dir.display()
        ));
    }
    let uid = current_effective_uid()
        .ok_or_else(|| format!("Unable to verify owner UID for `{}`", dir.display()))?;
    if meta.uid() != uid {
        return Err(format!(
            "HTTP cache dir `{}` is not owned by current user",
            dir.display()
        ));
    }
    Ok(())
}

#[cfg(unix)]
pub(in crate::http_asset_loader) fn ensure_private_cache_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    match std::fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if let Err(ce) = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
            {
                if ce.kind() != ErrorKind::AlreadyExists {
                    return Err(format!(
                        "Failed creating HTTP cache dir `{}`: {ce}",
                        dir.display()
                    ));
                }
            }
        }
        Err(e) => {
            return Err(format!(
                "Failed inspecting HTTP cache dir `{}`: {e}",
                dir.display()
            ));
        }
    }
    verify_private_cache_dir(dir)
}

#[cfg(not(unix))]
pub(in crate::http_asset_loader) fn verify_private_cache_dir(dir: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("Failed inspecting HTTP cache dir `{}`: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() || is_reparse_point(&meta) {
        return Err(format!(
            "HTTP cache dir `{}` is not a real directory",
            dir.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub(in crate::http_asset_loader) fn ensure_private_cache_dir(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {
            std::fs::create_dir_all(dir).map_err(|ce| {
                format!("Failed creating HTTP cache dir `{}`: {ce}", dir.display())
            })?;
        }
        Err(e) => {
            return Err(format!(
                "Failed inspecting HTTP cache dir `{}`: {e}",
                dir.display()
            ));
        }
    }
    verify_private_cache_dir(dir)
}

fn cleanup_tmp_with_err(op: &str, target: &Path, tmp_path: &Path, err: std::io::Error) -> String {
    let mut msg = format!(
        "Failed HTTP asset cache {op} for `{}`: {err}",
        target.display()
    );
    if let Err(rm_err) = std::fs::remove_file(tmp_path) {
        if rm_err.kind() != std::io::ErrorKind::NotFound {
            msg.push_str(&format!(
                "; failed removing temp `{}`: {rm_err}",
                tmp_path.display()
            ));
        }
    }
    msg
}

pub(in crate::http_asset_loader) fn hex_nibble(v: u8) -> char {
    match v {
        0..=9 => (b'0' + v) as char,
        _ => (b'a' + (v - 10)) as char,
    }
}

pub(in crate::http_asset_loader) fn prune_disk_cache_dir(
    dir: &Path,
    max_entries: usize,
    max_bytes: u64,
) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf, u64)> = Vec::new();
    let mut total_bytes = 0_u64;
    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("asset") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || is_reparse_point(&meta) {
            continue;
        }
        let len = meta.len();
        let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        files.push((mtime, path, len));
    }
    if files.len() <= max_entries && total_bytes <= max_bytes {
        return;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut remaining = files.len();
    for (_mtime, path, len) in files {
        if remaining <= max_entries && total_bytes <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}
