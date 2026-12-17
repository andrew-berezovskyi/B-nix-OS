#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("Build this sample for x86_64-unknown-none and run it in B-nix OS.");
    std::process::exit(2);
}

#[cfg(target_os = "none")]
mod native {
    use bnix_render::{
        Layout, PixelFormat, Rect, SurfaceMut,
        animation::Motion,
        boot_contour::{BootContour, stroke::LeafStroke},
    };
    use bnix_runtime::{exit, write_console};
    use bnix_sdk_ui_components::{HEIGHT, REFERENCES, RGBA_BYTES, WIDTH, checks_reference, render};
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
        if !verify_contour_fixture(pixels) {
            exit(3);
        }
        if write_console(b"SDK_UI_COMPONENTS: pixels verified\n").is_err() {
            exit(1);
        }
        exit(0);
    }

    fn verify_contour_fixture(pixels: &mut [u8; RGBA_BYTES]) -> bool {
        const VIEWPORT: Rect = Rect {
            x: 0,
            y: 0,
            width: WIDTH,
            height: HEIGHT,
        };
        const RGB: [u8; 3] = [70, 110, 170];

        pixels.fill(0);
        let Ok(layout) = Layout::new(WIDTH, HEIGHT, WIDTH as usize * 4, PixelFormat::Rgba8888)
        else {
            return false;
        };
        let Ok(mut surface) = SurfaceMut::new(layout, pixels) else {
            return false;
        };
        let Ok(stroke) = LeafStroke::new((4, 0), 128, 2) else {
            return false;
        };
        // The fixed work count is a test fixture. No boot clock or native
        // service contributes measurement or readiness to this example.
        let mut contour = BootContour::new(0, Motion::Reduced);
        if contour.measure(1, 4, 0).is_err() {
            return false;
        }
        let Ok(frame) = contour.sample(0) else {
            return false;
        };
        if frame.can_reveal()
            || !matches!(
                stroke.paint(&mut surface, &frame, RGB, VIEWPORT),
                Ok(Some(_))
            )
        {
            return false;
        }

        let pixels = black_box(&*pixels);
        // The seam lies at (70.096, 4.500) in this viewport. The far-future
        // stem and distant canvas remain transparent during this prefix.
        let at = |x: usize, y: usize| {
            let offset = (y * WIDTH as usize + x) * 4;
            &pixels[offset..offset + 4]
        };
        at(70, 4) == [70, 110, 170, 255] && at(25, 126) == [0; 4] && at(391, 127) == [0; 4]
    }

    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        exit(2);
    }
}
