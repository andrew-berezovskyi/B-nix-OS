#![no_std]
#![no_main]

use core::arch::{asm, global_asm};
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut, read_volatile, with_exposed_provenance, write_volatile};

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov rdi, rsp",
    "call elf_probe",
    "ud2",
);

static mut DATA: u64 = 0xf1a2_4680_3679_abcd;
static mut BSS: [u8; 8192] = [0; 8192];

fn exit(status: u64) -> ! {
    // SAFETY: The native process ABI defines RAX=0 and RDI as the exit status.
    unsafe { asm!("syscall", "ud2", in("rax") 0_u64, in("rdi") status, options(noreturn)) };
}

unsafe fn string_at(address: u64, expected: &[u8]) -> bool {
    let pointer = with_exposed_provenance::<u8>(address as usize);
    // SAFETY: The caller uses only the strings supplied on the fixed probe stack.
    // The expected value includes the NUL byte.
    expected
        .iter()
        .enumerate()
        .all(|(offset, byte)| unsafe { read_volatile(pointer.add(offset)) == *byte })
}

#[unsafe(no_mangle)]
extern "C" fn elf_probe(stack: *const u64) -> ! {
    if !stack.addr().is_multiple_of(16) {
        exit(90);
    }
    // SAFETY: This linked probe is launched with two arguments, one environment
    // string, and three auxiliary pairs. Read only that initial vector.
    let valid = unsafe {
        *stack == 2
            && string_at(*stack.add(1), b"bnix-elf-probe\0")
            && string_at(*stack.add(2), b"m3\0")
            && *stack.add(3) == 0
            && string_at(*stack.add(4), b"BNIX_STAGE=M3\0")
            && *stack.add(5) == 0
            && *stack.add(6) == 6
            && *stack.add(7) == 4096
            && *stack.add(8) == 9
            && *stack.add(9) == 0x410000
            && *stack.add(10) == 0
            && *stack.add(11) == 0
    };
    if !valid {
        exit(91);
    }
    // SAFETY: The single user thread owns these linked data objects.
    // Volatile access prevents the compiler from assuming BSS initialization.
    unsafe {
        if read_volatile(addr_of!(DATA)) != 0xf1a2_4680_3679_abcd {
            exit(92);
        }
        let bss = addr_of_mut!(BSS).cast::<u8>();
        for offset in 0..8192 {
            if read_volatile(bss.add(offset)) != 0 {
                exit(93);
            }
        }
        write_volatile(bss.add(8191), 0x5a);
        if read_volatile(bss.add(8191)) != 0x5a {
            exit(94);
        }
    }
    let marker = b"elf-probe: argv env bss ok\n";
    let result: u64;
    // SAFETY: RAX=1 is the native write call and the kernel validates the
    // immutable linked buffer. SYSCALL clobbers RCX and R11.
    unsafe {
        asm!("syscall", inlateout("rax") 1_u64 => result,
            in("rdi") 1_u64, in("rsi") marker.as_ptr(), in("rdx") marker.len(),
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    exit(if result == marker.len() as u64 { 0 } else { 95 });
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(96)
}
