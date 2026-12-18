//! Executable memory: a region code is written into, run from and patched
//! in place.
//!
//! Code is never writable and executable at once (W^X), as Apple Silicon
//! requires and as hardened systems prefer. Each write makes the region
//! writable, copies, makes it executable again and flushes the instruction
//! cache, which ARM64 needs after code changes.
//!
//! - Windows: `VirtualAlloc`, `VirtualProtect`, `FlushInstructionCache`.
//! - macOS on ARM64: `mmap` with `MAP_JIT`, toggled per thread with
//!   `pthread_jit_write_protect_np`, then `sys_icache_invalidate`. A
//!   signed app with the hardened runtime also needs the
//!   `com.apple.security.cs.allow-jit` entitlement.
//! - Linux, Android and Intel macOS: `mmap` and `mprotect`; on ARM64 the
//!   cache is flushed by hand (`dc cvau`, `ic ivau`).
//!
//! Single-threaded: code must not run on one thread while another writes.

use std::io;

pub struct ExecMemory {
    ptr: *mut u8,
    len: usize,
    page: usize,
    used: usize,
}

// The region is plain memory; ExecMemory owns it.
unsafe impl Send for ExecMemory {}

impl ExecMemory {
    /// Reserve `len` bytes, rounded up to whole pages.
    pub fn new(len: usize) -> io::Result<Self> {
        let page = sys::page_size();
        let len = len.max(1).next_multiple_of(page);
        let ptr = unsafe { sys::map(len)? };
        Ok(Self { ptr, len, page, used: 0 })
    }

    pub fn capacity(&self) -> usize {
        self.len
    }

    pub fn used(&self) -> usize {
        self.used
    }

    /// Append code, 16-byte aligned; its offset, or `None` when full.
    pub fn push(&mut self, code: &[u8]) -> Option<usize> {
        let at = self.used.next_multiple_of(16);
        if at + code.len() > self.len {
            return None;
        }
        self.write(at, code);
        self.used = at + code.len();
        Some(at)
    }

    /// Overwrite code at `offset`: emitting and patching both come here.
    /// Only the pages written to change protection.
    ///
    /// Panics if the bytes run past the region.
    pub fn write(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= self.len, "write past the end of executable memory");
        if bytes.is_empty() {
            return;
        }
        let first = offset / self.page * self.page;
        let pages = (offset + bytes.len()).next_multiple_of(self.page) - first;
        unsafe {
            let at = self.ptr.add(first);
            sys::writable(at, pages, true);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.ptr.add(offset), bytes.len());
            sys::writable(at, pages, false);
            sys::flush(self.ptr.add(offset), bytes.len());
        }
    }

    /// The address of `offset`, to call or to aim a branch at.
    pub fn address(&self, offset: usize) -> *const u8 {
        assert!(offset < self.len);
        unsafe { self.ptr.add(offset) }
    }

    /// Forget all code; the memory stays mapped.
    pub fn clear(&mut self) {
        self.used = 0;
    }
}

impl Drop for ExecMemory {
    fn drop(&mut self) {
        unsafe { sys::unmap(self.ptr, self.len) }
    }
}

#[cfg(windows)]
mod sys {
    use std::io;
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        VirtualProtect,
    };
    use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    pub fn page_size() -> usize {
        let mut info: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut info) };
        info.dwPageSize as usize
    }

    pub unsafe fn map(len: usize) -> io::Result<*mut u8> {
        let p = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ) };
        if p.is_null() { Err(io::Error::last_os_error()) } else { Ok(p.cast()) }
    }

    pub unsafe fn writable(ptr: *mut u8, len: usize, on: bool) {
        let mut old = 0;
        let prot = if on { PAGE_READWRITE } else { PAGE_EXECUTE_READ };
        let ok = unsafe { VirtualProtect(ptr.cast(), len, prot, &mut old) };
        assert!(ok != 0, "VirtualProtect: {}", io::Error::last_os_error());
    }

    pub unsafe fn flush(ptr: *const u8, len: usize) {
        unsafe { FlushInstructionCache(GetCurrentProcess(), ptr.cast(), len) };
    }

    pub unsafe fn unmap(ptr: *mut u8, _len: usize) {
        unsafe { VirtualFree(ptr.cast(), 0, MEM_RELEASE) };
    }
}

#[cfg(unix)]
mod sys {
    use std::io;

    #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))]
    unsafe extern "C" {
        fn pthread_jit_write_protect_np(enabled: libc::c_int);
        fn sys_icache_invalidate(start: *mut libc::c_void, len: libc::size_t);
    }

    pub fn page_size() -> usize {
        unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize }
    }

    pub unsafe fn map(len: usize) -> io::Result<*mut u8> {
        #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))]
        let (prot, flags) = (
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT,
        );
        #[cfg(not(all(target_vendor = "apple", target_arch = "aarch64")))]
        let (prot, flags) = (libc::PROT_READ | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON);
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, prot, flags, -1, 0) };
        if p == libc::MAP_FAILED { Err(io::Error::last_os_error()) } else { Ok(p.cast()) }
    }

    pub unsafe fn writable(ptr: *mut u8, len: usize, on: bool) {
        #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))]
        {
            let _ = (ptr, len);
            unsafe { pthread_jit_write_protect_np(!on as libc::c_int) };
        }
        #[cfg(not(all(target_vendor = "apple", target_arch = "aarch64")))]
        {
            let prot = if on { libc::PROT_READ | libc::PROT_WRITE } else { libc::PROT_READ | libc::PROT_EXEC };
            let r = unsafe { libc::mprotect(ptr.cast(), len, prot) };
            assert!(r == 0, "mprotect: {}", io::Error::last_os_error());
        }
    }

    pub unsafe fn flush(ptr: *const u8, len: usize) {
        #[cfg(all(target_vendor = "apple", target_arch = "aarch64"))]
        unsafe {
            sys_icache_invalidate(ptr as *mut _, len)
        };
        #[cfg(all(target_arch = "aarch64", not(target_vendor = "apple")))]
        unsafe {
            flush_aarch64(ptr, len)
        };
        // x86 keeps its instruction cache coherent.
        #[cfg(not(target_arch = "aarch64"))]
        let _ = (ptr, len);
    }

    /// Clean the data cache to the point of unification, then invalidate
    /// the instruction cache, line by line (what `__clear_cache` does).
    #[cfg(all(target_arch = "aarch64", not(target_vendor = "apple")))]
    unsafe fn flush_aarch64(ptr: *const u8, len: usize) {
        use std::arch::asm;
        let ctr: u64;
        unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr) };
        let dline = 4usize << ((ctr >> 16) & 15);
        let iline = 4usize << (ctr & 15);
        let (start, end) = (ptr as usize, ptr as usize + len);
        let mut a = start & !(dline - 1);
        while a < end {
            unsafe { asm!("dc cvau, {}", in(reg) a) };
            a += dline;
        }
        unsafe { asm!("dsb ish") };
        let mut a = start & !(iline - 1);
        while a < end {
            unsafe { asm!("ic ivau, {}", in(reg) a) };
            a += iline;
        }
        unsafe { asm!("dsb ish", "isb") };
    }

    pub unsafe fn unmap(ptr: *mut u8, len: usize) {
        unsafe { libc::munmap(ptr.cast(), len) };
    }
}
