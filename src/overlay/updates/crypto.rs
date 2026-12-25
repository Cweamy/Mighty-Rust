//! Windows CNG. The public pin is a BCRYPT_ECCPUBLIC_BLOB for P-256.
use super::Result;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::*;

pub(super) type Public = [u8; 72];
const BAD: &str = "Release signature invalid. Update skipped.";
struct Key(BCRYPT_KEY_HANDLE);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyKey(self.0);
        }
    }
}

pub(super) fn digest(bytes: &[u8]) -> Result<[u8; 32]> {
    let len = u32::try_from(bytes.len()).map_err(|_| super::INVALID)?;
    let mut hash = [0; 32];
    // System pseudo-handles are borrowed, only key handles need closing.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            len,
            hash.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return Err("Windows could not verify the file.");
    }
    Ok(hash)
}

pub(super) fn verify(pin: &Public, body: &[u8], signature: &[u8]) -> Result<()> {
    if signature.len() != 64
        || pin[..4] != BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes()
        || pin[4..8] != 32u32.to_le_bytes()
    {
        return Err(BAD);
    }
    let hash = digest(body)?;
    let mut raw = null_mut();
    // All lengths are fixed above. CNG validates the imported curve point.
    unsafe {
        if BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            null_mut(),
            BCRYPT_ECCPUBLIC_BLOB,
            &mut raw,
            pin.as_ptr(),
            72,
            0,
        ) != 0
        {
            return Err(BAD);
        }
        let key = Key(raw);
        if BCryptVerifySignature(key.0, null(), hash.as_ptr(), 32, signature.as_ptr(), 64, 0) != 0 {
            return Err(BAD);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn sign_once(body: &[u8]) -> (Public, [u8; 64]) {
    // Throwaway in-memory pair. No key storage provider or private export.
    let hash = digest(body).unwrap();
    let mut public = [0; 72];
    let mut signature = [0; 64];
    let mut raw = null_mut();
    let mut len = 0;
    unsafe {
        assert_eq!(
            BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut raw, 256, 0),
            0
        );
        let key = Key(raw);
        assert_eq!(BCryptFinalizeKeyPair(key.0, 0), 0);
        assert_eq!(
            BCryptExportKey(
                key.0,
                null_mut(),
                BCRYPT_ECCPUBLIC_BLOB,
                public.as_mut_ptr(),
                72,
                &mut len,
                0
            ),
            0
        );
        assert_eq!(len, 72);
        assert_eq!(
            BCryptSignHash(
                key.0,
                null(),
                hash.as_ptr(),
                32,
                signature.as_mut_ptr(),
                64,
                &mut len,
                0
            ),
            0
        );
        assert_eq!(len, 64);
    }
    (public, signature)
}
