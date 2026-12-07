//! Workaround: rust-skia's prebuilt Android `libskia.a` (0.157) calls
//! `std::__ndk1::__hash_memory(const void*, size_t)`, which newer libc++
//! exports from its library, but the libc++ in NDK r29 neither defines nor
//! declares it. Without it the app fails to load ("cannot locate symbol
//! _ZNSt6__ndk113__hash_memoryEPKvm").
//!
//! libc++ only needs this to return the same hash for the same bytes within
//! one process (it backs `std::hash` for strings and memory blocks), so a
//! 64-bit FNV-1a with a final mix is enough. Remove this once the Skia
//! binaries and our NDK agree, or Skia is built from source.

/// `std::__ndk1::__hash_memory(void const*, unsigned long)`
///
/// # Safety
/// `ptr` must point to `len` readable bytes, as libc++ guarantees.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _ZNSt6__ndk113__hash_memoryEPKvm(ptr: *const u8, len: usize) -> usize {
    let bytes = if len == 0 {
        &[][..]
    } else {
        // SAFETY: the caller passes a valid range.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Finalizer from splitmix64, so low bits (used for bucket indices) mix well.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    h as usize
}
