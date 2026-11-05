use crate::identity::IdentityKeypair;
use std::ffi::CString;
use std::os::raw::c_char;

/// Generate a new identity from a 32-byte seed.
/// # Safety
/// `seed_ptr` must be either null or a valid pointer to 32 readable bytes.
#[no_mangle]
pub unsafe extern "C" fn core_crypto_generate_identity(seed_ptr: *const u8) -> *mut c_char {
    if seed_ptr.is_null() {
        return std::ptr::null_mut();
    }

    let mut seed = [0u8; 32];
    unsafe {
        std::ptr::copy_nonoverlapping(seed_ptr, seed.as_mut_ptr(), 32);
    }

    let keypair = IdentityKeypair::from_seed(&seed);
    let pub_b64 = keypair.public_key_base64();

    match CString::new(pub_b64) {
        Ok(c_str) => c_str.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Free a string allocated by `core_crypto_generate_identity`.
/// # Safety
/// `ptr` must be either null or a pointer previously returned by `core_crypto_generate_identity`.
#[no_mangle]
pub unsafe extern "C" fn core_crypto_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}
