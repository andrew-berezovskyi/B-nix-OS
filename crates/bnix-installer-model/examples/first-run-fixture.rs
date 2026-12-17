//! Disposable Linux/WSL first-run draft and confirmation fixture.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "first-run-fixture/host.rs"]
mod host;

fn main() -> std::process::ExitCode {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if let Err(error) = host::run() {
            eprintln!("first-run-fixture: {error}");
            return std::process::ExitCode::FAILURE;
        }
        std::process::ExitCode::SUCCESS
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        eprintln!("first-run-fixture requires Linux or WSL on x86-64");
        std::process::ExitCode::FAILURE
    }
}
