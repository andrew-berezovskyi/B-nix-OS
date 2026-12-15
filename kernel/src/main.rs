#![no_std]
#![no_main]

mod arch;
mod boot;
mod memory;

use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    arch::disable_interrupts();
    arch::serial::init();
    arch::serial::line(format_args!(
        "B-nix OS {} x86_64",
        env!("CARGO_PKG_VERSION")
    ));
    arch::exceptions::init();

    let cpu = arch::cpu::detect().unwrap_or_else(|error| panic!("{error}"));
    let info = boot::inspect(cpu.physical_bits).unwrap_or_else(|error| panic!("{error}"));
    arch::serial::line(format_args!(
        "BNIX_METADATA uefi64 revision={} hhdm={:#x} regions={} usable={} phys_bits={} virt_bits={} sse2={} xsave={}",
        boot::BASE_REVISION,
        info.hhdm,
        info.region_count,
        info.usable_bytes,
        cpu.physical_bits,
        cpu.virtual_bits,
        cpu.sse2,
        cpu.xsave,
    ));
    // SAFETY: This is the only BSP entry. No code has allocated usable memory
    // yet, and this boot path retains Limine's HHDM for the allocator's lifetime.
    let (frames, metadata_base) = unsafe { memory::init(&info) };
    let ticks = arch::timer::probe().unwrap_or_else(|error| panic!("{error}"));
    arch::serial::line(format_args!("BNIX_PIT ticks={ticks}"));
    match info.framebuffer {
        Ok(Some(framebuffer)) => {
            framebuffer.draw_boot_indicator();
            arch::serial::line(format_args!(
                "BNIX_FB_OK {}x{}",
                framebuffer.width, framebuffer.height
            ));
        }
        Ok(None) => arch::serial::line(format_args!("BNIX_FB_UNAVAILABLE")),
        Err(reason) => arch::serial::line(format_args!("BNIX_FB_REJECTED {reason}")),
    }
    arch::serial::line(format_args!("BNIX_BOOT_OK"));
    #[cfg(feature = "vm-test")]
    {
        if option_env!("BNIX_MEMORY_TEST") == Some("1") {
            memory::self_test(frames, info.hhdm, metadata_base);
            arch::finish(true);
        }
        arch::exceptions::run_test();
    }
    #[cfg(not(feature = "vm-test"))]
    {
        let _ = (frames, metadata_base);
        arch::halt();
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    arch::disable_interrupts();
    arch::serial::line(format_args!("BNIX_PANIC {info}"));
    arch::finish(false)
}
