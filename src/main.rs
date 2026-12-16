use std::process::ExitCode;

fn main() -> ExitCode {
    // Another process of the same user then can't read this one's environment, memory or descriptors.
    // Linux makes a process dumpable again when it execs, so feed parser children set this themselves.
    #[cfg(target_os = "linux")]
    if let Err(error) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
        eprintln!("offprint couldn't hide its memory from other processes: {error}");
        return ExitCode::FAILURE;
    }

    app::configure().run()
}
