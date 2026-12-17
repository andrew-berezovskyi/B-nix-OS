//! Local envelope assembly and signature verification via an explicit OpenSSL 3 provider.

#[cfg(target_os = "linux")]
mod host;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    {
        if let Err(error) = host::run() {
            eprintln!("catalog-envelope: {error}");
            return std::process::ExitCode::FAILURE;
        }
        std::process::ExitCode::SUCCESS
    }
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("catalog-envelope requires Linux or WSL");
        std::process::ExitCode::FAILURE
    }
}
