#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("Build this sample for x86_64-unknown-none and run it in B-nix OS.");
    std::process::exit(2);
}

#[cfg(target_os = "none")]
mod native {
    use bnix_runtime::{exit, write_console};
    use bnix_sdk_ui_components::{REFERENCES, RGBA_BYTES, checks_reference, render};
    use core::{arch::global_asm, hint::black_box, panic::PanicInfo};

    // Keep the canvas in process-private BSS, outside the initial user stack.
    static mut CANVAS: [u8; RGBA_BYTES] = [0; RGBA_BYTES];

    // Match the loader's 16-byte initial stack alignment to the System V
    // function-entry convention by using CALL. The Rust body never returns.
    global_asm!(
        r#".section .text.entry,"ax""#,
        ".global _start",
        "_start:",
        "call verify_bnix_ui",
        "ud2",
    );

    #[unsafe(no_mangle)]
    extern "C" fn verify_bnix_ui() -> ! {
        // SAFETY: the single entry thread takes the only reference to this
        // private static and never reenters this function. No buffer is shared
        // with another process, the kernel, or a display device.
        let canvas = &raw mut CANVAS;
        let pixels = unsafe { &mut *canvas };
        if !black_box(&*pixels).iter().all(|&byte| byte == 0) {
            exit(3);
        }
        for (mode, _) in REFERENCES {
            if render(mode, pixels).is_err() || !checks_reference(mode, black_box(&*pixels)) {
                exit(3);
            }
        }
        if write_console(b"SDK_UI_COMPONENTS: pixels verified\n").is_err() {
            exit(1);
        }
        exit(0);
    }

    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        exit(2);
    }
}
