//! Lower the calling thread's scheduling priority (best effort).

/// Windows: `THREAD_PRIORITY_LOWEST`. Linux: nice 10 for this thread only.
/// Elsewhere: nothing. Failures are ignored.
pub(crate) fn lower_this_thread() {
    #[cfg(windows)]
    // SAFETY: GetCurrentThread returns a pseudo-handle for this thread;
    // SetThreadPriority only changes its scheduling priority.
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: plain syscalls on this thread's own id.
    unsafe {
        let tid = libc::gettid();
        libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, 10);
    }
}
