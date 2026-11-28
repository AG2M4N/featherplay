//! Private bytes and heap compaction; for the measurements, the commit charge, the heaps'
//! summaries and the private allocations.

/// This process's private bytes (what Task Manager calls the commit size).
pub fn private_bytes() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters {
        cb: std::mem::size_of::<Counters>() as u32,
        ..Default::default()
    };
    // SAFETY: this process's pseudo-handle and a counters struct of the size it says.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok == 0 { 0 } else { c.private as u64 }
}

/// Nothing to tune on Windows: the heap gives its big blocks back as they're freed (Linux's
/// version keeps glibc doing the same).
#[inline]
pub fn tune_allocator() {}

/// Hands the heaps' free pages back to Windows: what Skia, DirectWrite and the drivers let go
/// of (the app's own allocations are mimalloc's, which the app collects first). A heap keeps
/// the free pages of its small blocks committed, so they'd still count as private memory.
///
/// First the low-fragmentation heap's caches (`HeapOptimizeResources`): the small blocks freed
/// sit there, committed, where `HeapCompact` doesn't reach. How much varied from run to run,
/// 0 to ~14 MB at 4K (2026-11-19); let go, minimised was ~6 MB lower on average. Then
/// `HeapCompact` on each heap.
pub fn compact_heaps() {
    /// `HEAP_OPTIMIZE_RESOURCES_INFORMATION`.
    #[repr(C)]
    struct OptimizeResources {
        version: u32,
        flags: u32,
    }
    /// `HeapOptimizeResources` in `HEAP_INFORMATION_CLASS`.
    const HEAP_OPTIMIZE_RESOURCES: i32 = 3;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeaps(count: u32, heaps: *mut isize) -> u32;
        fn HeapCompact(heap: isize, flags: u32) -> usize;
        fn HeapSetInformation(
            heap: isize,
            class: i32,
            info: *const OptimizeResources,
            len: usize,
        ) -> i32;
    }
    let info = OptimizeResources {
        // HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION
        version: 1,
        flags: 0,
    };
    // SAFETY: no heap (0) means every heap of the process with a low-fragmentation heap; the
    // structure is the one the class takes, of the size passed, and lives for the call.
    unsafe {
        HeapSetInformation(
            0,
            HEAP_OPTIMIZE_RESOURCES,
            &info,
            std::mem::size_of::<OptimizeResources>(),
        )
    };
    let mut heaps = [0isize; 32];
    // SAFETY: a buffer of `heaps.len()` handles; the call fills at most that many.
    let n = unsafe { GetProcessHeaps(heaps.len() as u32, heaps.as_mut_ptr()) } as usize;
    for &heap in &heaps[..n.min(heaps.len())] {
        // SAFETY: a heap of this process, from GetProcessHeaps.
        unsafe { HeapCompact(heap, 0) };
    }
}

/// The process's commit charge now and at its peak, in bytes. `None` if Windows didn't say.
#[cfg(feature = "perf")]
pub fn commit_charge() -> Option<(usize, usize)> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut c = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: the pseudo-handle of the current process is always valid, and `c` is a live
    // local of the size passed.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut c,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    }
    .ok()?;
    Some((c.PagefileUsage, c.PeakPagefileUsage))
}

/// The process heaps' allocated and committed bytes, from their summaries (`HeapSummary`).
#[cfg(feature = "perf")]
pub fn heap_summary() -> (usize, usize) {
    #[repr(C)]
    struct HeapSummary {
        cb: u32,
        allocated: usize,
        committed: usize,
        reserved: usize,
        max_reserve: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeaps(n: u32, heaps: *mut isize) -> u32;
        fn HeapSummary(heap: isize, flags: u32, s: *mut HeapSummary) -> i32;
    }
    let mut heaps = [0isize; 64];
    // SAFETY: a buffer of 64 handles.
    let n = unsafe { GetProcessHeaps(64, heaps.as_mut_ptr()) } as usize;
    let (mut allocated, mut committed) = (0, 0);
    for &h in &heaps[..n.min(64)] {
        let mut s = HeapSummary {
            cb: std::mem::size_of::<HeapSummary>() as u32,
            allocated: 0,
            committed: 0,
            reserved: 0,
            max_reserve: 0,
        };
        // SAFETY: a heap handle from GetProcessHeaps and a sized summary.
        if unsafe { HeapSummary(h, 0, &mut s) } != 0 {
            allocated += s.allocated;
            committed += s.committed;
        }
    }
    (allocated, committed)
}

/// The committed private bytes of each allocation in the process's address space (its
/// regions summed by allocation base), in address order.
#[cfg(feature = "perf")]
pub fn private_allocations() -> Vec<usize> {
    // The `windows` crate's, as the harness's `perf::private_regions` declares its own.
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQuery,
    };

    let mut by_base: std::collections::BTreeMap<usize, usize> = Default::default();
    let mut addr = 0usize;
    loop {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: querying our own address space into a sized struct.
        let got = unsafe {
            VirtualQuery(
                Some(addr as *const std::ffi::c_void),
                &mut m,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        };
        if got == 0 {
            break;
        }
        if m.State == MEM_COMMIT && m.Type == MEM_PRIVATE {
            *by_base.entry(m.AllocationBase as usize).or_default() += m.RegionSize;
        }
        if m.RegionSize == 0 {
            break;
        }
        addr = m.BaseAddress as usize + m.RegionSize;
    }
    by_base.into_values().collect()
}
