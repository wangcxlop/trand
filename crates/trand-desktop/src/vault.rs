use anyhow::Result;
use trand_core::nearby::Vault;

pub struct SystemVault;

#[cfg(windows)]
fn crypt(data: &[u8], protect: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads input synchronously. A successful call hands us
    // an allocated buffer; copy it before calling LocalFree exactly once.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }
}

#[cfg(windows)]
fn path() -> Result<std::path::PathBuf> {
    Ok(std::path::PathBuf::from(std::env::var("LOCALAPPDATA")?)
        .join("Trand")
        .join("peers.v1"))
}

#[cfg(windows)]
impl Vault for SystemVault {
    fn load(&self) -> Result<Option<Vec<u8>>> {
        match std::fs::read(path()?) {
            Ok(bytes) => Ok(Some(crypt(&bytes, false)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn save(&self, bytes: &[u8]) -> Result<()> {
        use std::io::Write;
        let dest = path()?;
        let parent = dest.parent().unwrap();
        std::fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&crypt(bytes, true)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(dest)?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Vault for SystemVault {
    fn load(&self) -> Result<Option<Vec<u8>>> {
        match security_framework::passwords::get_generic_password("local.trand.desktop", "peers.v1")
        {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.code() == -25300 => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn save(&self, b: &[u8]) -> Result<()> {
        Ok(security_framework::passwords::set_generic_password(
            "local.trand.desktop",
            "peers.v1",
            b,
        )?)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Vault for SystemVault {
    fn load(&self) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn save(&self, _: &[u8]) -> Result<()> {
        anyhow::bail!("no system vault")
    }
}

#[cfg(all(test, windows))]
#[test]
fn dpapi_round_trip() {
    let value = b"synthetic test";
    let encrypted = crypt(value, true).unwrap();
    assert_ne!(encrypted, value);
    assert_eq!(crypt(&encrypted, false).unwrap(), value);
}
