use std::process::ExitCode;

fn main() -> ExitCode {
    // A process of the same user without `CAP_SYS_PTRACE` then gets no new access to this one's environment,
    // memory or descriptors. Linux sets dumpability anew on every exec, so this runs first in every offprint
    // process, each feed parser child included, which starts as this same binary.
    #[cfg(target_os = "linux")]
    if let Err(error) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
        eprintln!("offprint couldn't hide its memory from other processes: {error}");
        return ExitCode::FAILURE;
    }

    app::configure().run()
}
