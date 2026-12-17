//! Local Linux/WSL catalogue checkpoint provider example.

#[cfg(target_os = "linux")]
mod host;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    {
        if let Err(error) = host::run() {
            eprintln!("catalog-checkpoint: {error}");
            return std::process::ExitCode::FAILURE;
        }
        std::process::ExitCode::SUCCESS
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("catalog-checkpoint requires Linux or WSL");
        std::process::ExitCode::FAILURE
    }
}
