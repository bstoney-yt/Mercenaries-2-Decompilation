//! Ending the process at once.

/// Makes the process's ordinary end hang, as a library's clean-up at exit
/// could: a C exit handler that never returns. For a test of [`end_now`].
#[cfg(windows)]
pub fn hang_at_exit() {
    unsafe extern "C" {
        fn atexit(handler: extern "C" fn()) -> std::ffi::c_int;
    }
    extern "C" fn hang() {
        loop {
            std::thread::park();
        }
    }
    // SAFETY: the C library keeps the function's address alone, and the
    // function is there for as long as the process.
    unsafe { atexit(hang) };
}

/// Ends the process with `code` now, whatever its other threads are doing:
/// nothing is flushed, dropped or waited for, and neither the C library's
/// exit handlers nor the libraries' own clean-up run (`std::process::exit`
/// runs them, and a thread stuck in a driver can hold what they wait for).
pub fn end_now(code: i32) -> ! {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: the pseudo handle is always valid and has the right to
        // end its own process; no memory is passed.
        let _ = unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn _exit(status: std::ffi::c_int) -> !;
        }
        // SAFETY: POSIX's `_exit` takes the status alone and never returns.
        unsafe { _exit(code) }
    }
    #[cfg(not(unix))]
    std::process::abort()
}
