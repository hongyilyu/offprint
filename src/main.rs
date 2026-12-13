use std::ffi::{c_int, c_long};
use std::process::ExitCode;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// `mi_option_purge_delay`'s place in `mi_option_e` in mimalloc.h, the same in mimalloc 2 and 3.
const MI_OPTION_PURGE_DELAY: c_int = 15;

unsafe extern "C" {
    fn mi_option_set_default(option: c_int, value: c_long);
}

fn main() -> ExitCode {
    // mimalloc hands freed pages back to the system only when a later free finds its purge delay
    // over, so a server that idles after a poll keeps what the poll freed. `MIMALLOC_PURGE_DELAY`
    // still overrides this.
    unsafe { mi_option_set_default(MI_OPTION_PURGE_DELAY, 0) };

    app::configure().run()
}
