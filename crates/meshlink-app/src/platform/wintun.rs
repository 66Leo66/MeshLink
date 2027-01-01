//! Extracts the embedded official `wintun.dll` (amd64, v0.14.1) on Windows and
//! registers its directory via `SetDllDirectoryW` so both EasyTier and VNT load
//! it seamlessly from a single distributed executable.

#[cfg(windows)]
mod imp {
    use anyhow::Context;
    use sha2::{Digest, Sha256};
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW;

    const WINTUN_DLL: &[u8] =
        include_bytes!("../../../../.deps/wintun/amd64/wintun.dll");
    const EXPECTED_SHA256: &str =
        "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce";

    pub fn ensure_wintun_loaded() -> anyhow::Result<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::temp_dir().into())
            .context("could not resolve LOCALAPPDATA for wintun extraction")?;
        let dir = base.join("MeshLink").join("bin");
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        let dll_path = dir.join("wintun.dll");

        let need_write = match std::fs::read(&dll_path) {
            Ok(existing) => !sha256_matches(&existing, EXPECTED_SHA256),
            Err(_) => true,
        };

        if need_write {
            let tmp_path = dir.join("wintun.dll.tmp");
            std::fs::write(&tmp_path, WINTUN_DLL)
                .with_context(|| format!("failed to write {}", tmp_path.display()))?;
            let _ = std::fs::rename(&tmp_path, &dll_path);
            if !dll_path.exists() {
                std::fs::copy(&tmp_path, &dll_path)
                    .with_context(|| format!("failed to install {}", dll_path.display()))?;
                let _ = std::fs::remove_file(&tmp_path);
            }
        }

        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 string kept alive for the call.
        let ok = unsafe { SetDllDirectoryW(wide.as_ptr()) };
        if ok == 0 {
            anyhow::bail!("SetDllDirectoryW failed for {}", dir.display());
        }
        Ok(dll_path)
    }

    fn sha256_matches(bytes: &[u8], expected_hex: &str) -> bool {
        let digest = Sha256::digest(bytes);
        hex::encode(digest).eq_ignore_ascii_case(expected_hex)
    }
}

#[cfg(windows)]
pub use imp::ensure_wintun_loaded;

#[cfg(not(windows))]
pub fn ensure_wintun_loaded() -> anyhow::Result<std::path::PathBuf> {
    Ok(std::path::PathBuf::new())
}
