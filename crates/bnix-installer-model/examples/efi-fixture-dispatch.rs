//! Read-only bridge from measured EFI inventory to the fixture execution model.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "efi-fixture-dispatch/host.rs"]
mod host;

fn main() -> std::process::ExitCode {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if let Err(error) = host::run() {
            eprintln!("efi-fixture-dispatch: {error}");
            return std::process::ExitCode::FAILURE;
        }
        std::process::ExitCode::SUCCESS
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    {
        eprintln!("efi-fixture-dispatch requires Linux or WSL on x86-64");
        std::process::ExitCode::FAILURE
    }
}
