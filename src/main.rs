use std::process::ExitCode;

fn main() -> ExitCode {
    // A process of the same user without `CAP_SYS_PTRACE` then can't read this one's environment, memory or
    // descriptors. Linux makes a process dumpable again when it execs a binary its user can read, so this
    // runs first in every offprint process, each feed parser child included, which starts as this same
    // binary. The image's binary is execute-only, so there Linux starts each process non-dumpable already.
    #[cfg(target_os = "linux")]
    if let Err(error) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
        eprintln!("offprint couldn't hide its memory from other processes: {error}");
        return ExitCode::FAILURE;
    }

    app::configure().run()
}
