//! Panic boundary for the C ABI.

/// Run `f`, catching any panic so it never unwinds across the C ABI boundary
/// into the host game (which would be undefined behaviour). On panic, returns
/// `default` and logs the error.
pub fn guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => {
            log::error!("panic caught at FFI boundary; returning default");
            default
        }
    }
}
