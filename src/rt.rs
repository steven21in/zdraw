//! What Rust's standard library asks of Windows, for a program that has only Zarus OS's
//! kernel under it (as in apps/player). The PDF reader needs the library's collections,
//! strings and traits; nothing here starts threads, opens files or prints, so most of these
//! are never called: they are there for the linker, say "no" (0), and libs/ holds empty
//! import libraries of the names the library asks for.

use std::arch::x86_64::{_rdrand64_step, _rdtsc};

type Call = extern "system" fn() -> u64;

extern "system" fn no() -> u64 {
    0
}

macro_rules! never {
    ($($name:ident)*) => { $(
        #[unsafe(no_mangle)]
        pub static $name: Call = no;
    )* };
}

never! {
    __imp_CloseHandle __imp_CreateMutexA __imp_FormatMessageW __imp_GetConsoleMode __imp_GetConsoleOutputCP
    __imp_GetCurrentDirectoryW __imp_GetCurrentProcess __imp_GetCurrentProcessId __imp_GetCurrentThreadId
    __imp_GetEnvironmentVariableW __imp_GetLastError __imp_GetModuleHandleW __imp_GetProcAddress __imp_GetStdHandle
    __imp_LoadLibraryA __imp_MultiByteToWideChar __imp_NtWriteFile __imp_ReleaseMutex __imp_RtlCaptureContext
    __imp_RtlLookupFunctionEntry __imp_RtlNtStatusToDosError __imp_RtlVirtualUnwind __imp_SetLastError
    __imp_WaitForSingleObject __imp_WaitForSingleObjectEx __imp_WideCharToMultiByte __imp_WriteConsoleW __imp_lstrlenW
    __imp_WakeByAddressAll __imp_WakeByAddressSingle __imp_NtQueryVolumeInformationFile __imp_SystemFunction036
    __imp_SwitchToThread __imp_FlsFree __imp_GetModuleHandleExW __imp_IsThreadAFiber
}

// The library keeps a few lists of its own on Windows' heap: ours, with each block's size
// before it.
const HEAD: usize = 16;

fn block(n: usize) -> std::alloc::Layout {
    // SAFETY: 16 is a power of two, and nothing asks for near the end of all addresses.
    unsafe { std::alloc::Layout::from_size_align_unchecked(n + HEAD, HEAD) }
}

extern "system" fn heap() -> usize {
    1
}
extern "system" fn heap_alloc(_heap: usize, _flags: u32, n: usize) -> *mut u8 {
    // SAFETY: a block with room for its size in front.
    unsafe {
        let p = std::alloc::alloc_zeroed(block(n));
        if p.is_null() {
            return p;
        }
        p.cast::<usize>().write(n);
        p.add(HEAD)
    }
}
extern "system" fn heap_free(_heap: usize, _flags: u32, p: *mut u8) -> i32 {
    if !p.is_null() {
        // SAFETY: `p` came from `heap_alloc`.
        unsafe {
            let p = p.sub(HEAD);
            std::alloc::dealloc(p, block(p.cast::<usize>().read()));
        }
    }
    1
}
extern "system" fn heap_more(h: usize, flags: u32, p: *mut u8, n: usize) -> *mut u8 {
    let q = heap_alloc(h, flags, n);
    if !q.is_null() {
        // SAFETY: both are blocks of ours, as long as said in front of them.
        unsafe { std::ptr::copy_nonoverlapping(p, q, p.sub(HEAD).cast::<usize>().read().min(n)) };
        heap_free(h, flags, p);
    }
    q
}
#[unsafe(no_mangle)]
pub static __imp_GetProcessHeap: extern "system" fn() -> usize = heap;
#[unsafe(no_mangle)]
pub static __imp_HeapAlloc: extern "system" fn(usize, u32, usize) -> *mut u8 = heap_alloc;
#[unsafe(no_mangle)]
pub static __imp_HeapReAlloc: extern "system" fn(usize, u32, *mut u8, usize) -> *mut u8 = heap_more;
#[unsafe(no_mangle)]
pub static __imp_HeapFree: extern "system" fn(usize, u32, *mut u8) -> i32 = heap_free;

// A list that a thread keeps for itself asks to be told when the thread ends (hayro has some,
// for photos in a PDF). This thread ends with the program, so nobody is ever told; but a "no"
// here stops the program.
extern "system" fn fls_alloc(_told: usize) -> u32 {
    0
}
extern "system" fn fls_set(_key: u32, _value: usize) -> i32 {
    1
}
#[unsafe(no_mangle)]
pub static __imp_FlsAlloc: extern "system" fn(usize) -> u32 = fls_alloc;
#[unsafe(no_mangle)]
pub static __imp_FlsSetValue: extern "system" fn(u32, usize) -> i32 = fls_set;

/// The time: a colour profile written anew would carry it. Always the same.
extern "system" fn time(to: *mut u64) {
    // SAFETY: the caller has room for it.
    unsafe { to.write_unaligned(134_000_000_000_000_000) };
}
#[unsafe(no_mangle)]
pub static __imp_GetSystemTimePreciseAsFileTime: extern "system" fn(*mut u64) = time;

/// Nothing is done when the program ends.
#[unsafe(no_mangle)]
pub extern "C" fn atexit(_f: usize) -> i32 {
    0
}

/// Named by what a caught panic would be; panics end the program.
#[unsafe(export_name = "??_7type_info@@6B@")]
pub static TYPE_INFO: [usize; 2] = [0; 2];

/// The length of a C string of 16-bit letters.
#[unsafe(no_mangle)]
pub extern "C" fn wcslen(s: *const u16) -> usize {
    // SAFETY: the caller's string ends with a 0.
    (0..).take_while(|&i| unsafe { s.add(i).read() } != 0).count()
}

/// With one thread nobody else holds a lock: there is nothing to wait for.
extern "system" fn wait(_at: *const u8, _is: *const u8, _size: usize, _ms: u32) -> i32 {
    1
}
#[unsafe(no_mangle)]
pub static __imp_WaitOnAddress: extern "system" fn(*const u8, *const u8, usize, u32) -> i32 = wait;

/// Seeds for hash maps: different each time, no secret.
extern "system" fn random(to: *mut u8, n: usize) -> i32 {
    // SAFETY: reading the time stamp counter does nothing else.
    let mut x = unsafe { _rdtsc() } | 1;
    for i in 0..n {
        x = x.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23);
        // SAFETY: the caller has room for `n` bytes at `to`.
        unsafe { to.add(i).write((x >> 32) as u8) };
    }
    1
}
#[unsafe(no_mangle)]
pub static __imp_ProcessPrng: extern "system" fn(*mut u8, usize) -> i32 = random;

/// Numbers nobody can guess, for safe connections: from the processor's own source.
extern "system" fn secret(_alg: *mut u8, to: *mut u8, n: u32, _flags: u32) -> i32 {
    #[target_feature(enable = "rdrand")]
    fn word() -> Option<u64> {
        // (It may be out of numbers for a moment.)
        let mut v = 0;
        (0..100).any(|_| _rdrand64_step(&mut v) == 1).then_some(v)
    }
    if !std::arch::is_x86_feature_detected!("rdrand") {
        return FAILED;
    }
    for i in (0..n as usize).step_by(8) {
        // SAFETY: the processor has the instruction.
        let Some(v) = (unsafe { word() }) else { return FAILED };
        let b = v.to_le_bytes();
        // SAFETY: the caller has room for `n` bytes at `to`.
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), to.add(i), (n as usize - i).min(8)) };
    }
    0
}
/// STATUS_UNSUCCESSFUL.
const FAILED: i32 = 0xC000_0001_u32 as i32;
#[unsafe(no_mangle)]
pub static __imp_BCryptGenRandom: extern "system" fn(*mut u8, *mut u8, u32, u32) -> i32 = secret;

// Thread-local values: the linker gathers them between `_tls_start` and `_tls_end` (sections
// are put in order by what follows the $), the kernel gives our thread its copy (src/user/pe.rs).
#[repr(C)]
pub struct TlsDirectory {
    start: *const u8,
    end: *const u8,
    index: *const u32,
    callbacks: usize,
    zeros: u32,
    flags: u32,
}
// SAFETY: only addresses, for the loader.
unsafe impl Sync for TlsDirectory {}

#[unsafe(no_mangle)]
pub static mut _tls_index: u32 = 0;
// (Writable, as the values between them: else they end up in a section of their own.)
#[unsafe(link_section = ".tls")]
#[unsafe(no_mangle)]
pub static mut _tls_start: u8 = 0;
#[unsafe(link_section = ".tls$ZZZ")]
#[unsafe(no_mangle)]
pub static mut _tls_end: u8 = 0;
#[used]
#[unsafe(no_mangle)]
pub static _tls_used: TlsDirectory = TlsDirectory { start: &raw const _tls_start, end: &raw const _tls_end, index: &raw const _tls_index, callbacks: 0, zeros: 0, flags: 0 };

// The C library's maths, by libm.
macro_rules! maths {
    ($($name:ident($($a:ident)*) $t:ty;)*) => { $(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($a: $t),*) -> $t {
            libm::$name($($a),*)
        }
    )* };
}

maths! {
    atan(a) f64; atan2(a b) f64; cbrt(a) f64; ceil(a) f64; cos(a) f64; exp2(a) f64; floor(a) f64; fma(a b c) f64; fmod(a b) f64;
    log(a) f64; log2(a) f64; pow(a b) f64; round(a) f64; sin(a) f64; tan(a) f64; trunc(a) f64;
    atan2f(a b) f32; cbrtf(a) f32; ceilf(a) f32; cosf(a) f32; exp2f(a) f32; expf(a) f32; floorf(a) f32; fmodf(a b) f32;
    log10f(a) f32; logf(a) f32; powf(a b) f32; roundf(a) f32; sinf(a) f32; tanf(a) f32; truncf(a) f32;
}

#[unsafe(no_mangle)]
pub extern "C" fn _hypot(a: f64, b: f64) -> f64 {
    libm::hypot(a, b)
}
#[unsafe(no_mangle)]
pub extern "C" fn _hypotf(a: f32, b: f32) -> f32 {
    libm::hypotf(a, b)
}
