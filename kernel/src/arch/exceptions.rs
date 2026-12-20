use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;

use super::{disable_interrupts, finish, serial};

global_asm!(include_str!("vectors.S"), vm_probe = const cfg!(feature = "vm-test") as u8);

const KERNEL_CODE: u16 = 0x08;
const DOUBLE_FAULT: usize = 8;
const TIMER_VECTOR: usize = 32;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Gate {
    offset_low: u16,
    selector: u16,
    ist: u8,
    attributes: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

impl Gate {
    pub(crate) const MISSING: Self = Self {
        offset_low: 0,
        selector: 0,
        ist: 0,
        attributes: 0,
        offset_mid: 0,
        offset_high: 0,
        reserved: 0,
    };

    pub(crate) fn interrupt(handler: unsafe extern "C" fn(), ist: u8, dpl: u8) -> Self {
        let address = handler as usize;
        Self {
            offset_low: address as u16,
            selector: KERNEL_CODE,
            ist,
            attributes: 0x8e | (dpl << 5), // Present interrupt gate.
            offset_mid: (address >> 16) as u16,
            offset_high: (address >> 32) as u32,
            reserved: 0,
        }
    }
}

#[repr(C, packed)]
struct TablePointer {
    limit: u16,
    base: *const Gate,
}

unsafe extern "C" {
    fn bnix_load_gdt();
    fn bnix_timer_irq();
    static bnix_exception_vectors: [unsafe extern "C" fn(); 32];
    static bnix_idt: UnsafeCell<[Gate; 256]>;
    static bnix_bsp_guard: u8;
    #[cfg(feature = "vm-test")]
    static bnix_bsp_stack: u8;
    static bnix_bsp_stack_top: u8;
    static bnix_rsp0_guard: u8;
    static bnix_rsp0_stack_top: u8;
    static bnix_df_guard: u8;
    static bnix_df_stack: u8;
    static bnix_df_stack_top: u8;
    static bnix_nmi_guard: u8;
    static bnix_nmi_stack_top: u8;
    static bnix_mc_guard: u8;
    static bnix_mc_stack_top: u8;
}

pub fn guarded_stacks() -> [(u64, u64); 5] {
    use core::ptr::addr_of;
    [
        (addr_of!(bnix_bsp_guard), addr_of!(bnix_bsp_stack_top)),
        (addr_of!(bnix_rsp0_guard), addr_of!(bnix_rsp0_stack_top)),
        (addr_of!(bnix_df_guard), addr_of!(bnix_df_stack_top)),
        (addr_of!(bnix_nmi_guard), addr_of!(bnix_nmi_stack_top)),
        (addr_of!(bnix_mc_guard), addr_of!(bnix_mc_stack_top)),
    ]
    .map(|(guard, top)| (guard.addr() as u64, top.addr() as u64))
}

pub fn init() {
    disable_interrupts();
    // SAFETY: The BSP owns this descriptor set. Assembly owns aligned IDT memory
    // and GDT/TSS storage. All required gates are written before LIDT.
    unsafe {
        bnix_load_gdt();
        let gates = bnix_idt.get().cast::<Gate>();
        for (vector, handler) in bnix_exception_vectors.iter().enumerate() {
            let ist = match vector {
                DOUBLE_FAULT => 1,
                2 => 2,  // NMI.
                18 => 3, // Machine check.
                _ => 0,
            };
            gates.add(vector).write(Gate::interrupt(*handler, ist, 0));
        }
        gates
            .add(TIMER_VECTOR)
            .write(Gate::interrupt(bnix_timer_irq, 0, 0));
        #[cfg(feature = "vm-test")]
        if option_env!("BNIX_USER_TEST").is_some() {
            gates
                .add(0x80)
                .write(Gate::interrupt(super::user::bnix_user_gate, 0, 3));
        }
        let descriptor = TablePointer {
            limit: (size_of::<[Gate; 256]>() - 1) as u16,
            base: gates,
        };
        asm!("lidt [{}]", in(reg) &descriptor, options(readonly, nostack, preserves_flags));
    }
}

/// Install the same normalized architectural exception stubs in a scoped
/// AP IDT. Critical vectors retain that AP's private IST selection.
#[cfg(feature = "vm-test")]
pub(super) fn ap_process_gate(vector: usize) -> Gate {
    let ist = match vector {
        DOUBLE_FAULT => 1,
        2 => 2,
        18 => 3,
        _ => 0,
    };
    // SAFETY: Assembly exports all 32 immutable architectural stubs.
    Gate::interrupt(unsafe { bnix_exception_vectors[vector] }, ist, 0)
}

#[cfg(feature = "vm-test")]
#[repr(C)]
struct NormalizedFaultFrame {
    vector: u64,
    code: u64,
    ip: u64,
    cs: u64,
    flags: u64,
    sp: u64,
    ss: u64,
}

#[cfg(feature = "vm-test")]
fn dispatch_ap_fault(vector: usize, code: u64, ip: u64, frame: usize, cs: u64, cr2: u64) -> ! {
    if cs == super::user::USER_CS
        && super::syscall::ap_exception_frame(frame, size_of::<NormalizedFaultFrame>())
    {
        // SAFETY: The current hardware AP owns the complete, aligned,
        // normalized exception frame on its exact guarded TSS RSP0. The
        // captured user SP is only a value and is never dereferenced here.
        let saved = unsafe { &*core::ptr::with_exposed_provenance::<NormalizedFaultFrame>(frame) };
        if saved.vector == vector as u64
            && saved.code == code
            && saved.ip == ip
            && saved.cs == cs
            && saved.ss == super::user::USER_SS
            && saved.flags & ((1 << 9) | (3 << 12))
                == if crate::process::ap_native_scheduler::current_preemptible() {
                    1 << 9
                } else {
                    0
                }
            && crate::process::record_fault(vector, code, cr2)
        {
            // SAFETY: The scoped AP's ordinary context recorded this exact
            // synchronous fault. Its alternate-GS scratch owns the suspended
            // supervisor caller and the shared terminal entry clears it.
            unsafe { super::user::bnix_resume_user_host() };
        }
    }
    // A supervisor, foreign, critical, or unowned fault cannot release any
    // ordinary context or signal successful hardware completion.
    super::halt()
}

#[unsafe(no_mangle)]
extern "C" fn bnix_exception(vector: usize, code: u64, ip: u64, frame: usize, cs: u64) -> ! {
    super::paging::clear_user_access();
    let cr2: u64;
    // SAFETY: Reading CR2 at CPL0 is permitted and changes no machine state.
    unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)) };
    #[cfg(feature = "vm-test")]
    if (super::ap_native_test::FAULT_ENABLED
        || super::ap_native_test::TIMER_ENABLED
        || super::ap_native_test::DEFERRED_ENABLED)
        && super::mp::current_registered_ap()
    {
        dispatch_ap_fault(vector, code, ip, frame, cs, cr2);
    }
    let on_double_fault_stack = (core::ptr::addr_of!(bnix_df_stack).addr()
        ..core::ptr::addr_of!(bnix_df_stack_top).addr())
        .contains(&frame);
    serial::line(format_args!(
        "BNIX_EXCEPTION vector={vector} error={code:#x} rip={ip:#x} cs={cs:#x} frame={frame:#x} df_ist={on_double_fault_stack} cr2={cr2:#x}"
    ));

    if cs == super::user::USER_CS
        && super::user::on_rsp0(frame, 7 * size_of::<u64>())
        && crate::process::record_fault(vector, code, cr2)
    {
        // SAFETY: A live process owner recorded the terminal outcome. This
        // abandons the user exception frame and resumes its suspended BSP call.
        unsafe { super::user::bnix_resume_user_host() };
    }

    #[cfg(feature = "vm-test")]
    {
        if crate::memory::paging::user_probe::accept_fault(vector, code, ip, frame, cs, cr2) {
            finish(true);
        }
        if option_env!("BNIX_FAULT") == Some("stack-guard")
            && vector == DOUBLE_FAULT
            && code == 0
            && on_double_fault_stack
            && (guarded_stacks()[0].0..core::ptr::addr_of!(bnix_bsp_stack).addr() as u64)
                .contains(&cr2)
        {
            serial::line(format_args!("BNIX_STACK_GUARD_FAULT cr2={cr2:#x}"));
            finish(true);
        }
        if vector == 14 && crate::memory::paging::test::accept_fault(code, ip, cr2) {
            finish(true);
        }
        let expected = match option_env!("BNIX_FAULT") {
            Some("ud") => Some(6),
            Some("de") => Some(0),
            Some("df") => Some(DOUBLE_FAULT),
            _ => None,
        };
        if expected == Some(vector)
            && code == 0
            && ip >= 0xffff_ffff_8000_0000
            && (vector == DOUBLE_FAULT) == on_double_fault_stack
        {
            serial::line(format_args!("BNIX_FAULT_OK vector={vector}"));
            finish(true);
        }
    }
    finish(false)
}

#[cfg(feature = "vm-test")]
pub fn run_test() -> ! {
    match option_env!("BNIX_FAULT") {
        None => finish(true),
        Some("ud") => {
            // SAFETY: The test IDT has a #UD gate. The handler terminates the VM.
            unsafe { asm!("ud2", options(noreturn)) }
        }
        Some("de") => {
            // SAFETY: The test IDT has a #DE gate. DIV by zero raises vector 0.
            unsafe { asm!("xor ecx, ecx", "div ecx", "ud2", options(noreturn)) }
        }
        Some("df") => {
            // SAFETY: Only this test, with maskable interrupts disabled and no
            // APs running, takes the #GP gate offline. Loading an out-of-range
            // selector raises #GP, and #NP during its delivery escalates to #DF.
            unsafe {
                (*bnix_idt.get())[13].attributes = 0;
                asm!("mov ax, 0xfff8", "mov ds, ax", "ud2", options(noreturn));
            }
        }
        Some("stack-guard") => {
            let guard = guarded_stacks()[0].0;
            let bottom = core::ptr::addr_of!(bnix_bsp_stack).addr();
            serial::line(format_args!(
                "BNIX_STACK_GUARD_ARMED start={guard:#x} end={bottom:#x}"
            ));
            // SAFETY: With interrupts disabled in this isolated VM, move RSP
            // to the bottom of its mapped stack and push into its guard. A
            // page fault cannot push its frame there either, so #DF uses IST1.
            unsafe { asm!("mov rsp, {}", "push rax", "ud2", in(reg) bottom, options(noreturn)) }
        }
        Some(other) => panic!("unknown exception test profile {other}"),
    }
}
