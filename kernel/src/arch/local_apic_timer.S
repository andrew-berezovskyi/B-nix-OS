/* Bounded private CPL0 AP local timer window. No HLT or user entry. */
.section .text
.global bnix_ap_boot_timer_window
bnix_ap_boot_timer_window:
    sti
    nop
.global bnix_ap_boot_timer_resume
bnix_ap_boot_timer_resume:
    cli
    ret

.global bnix_ap_boot_timer_gate
bnix_ap_boot_timer_gate:
    cld
    pushfq
    and qword ptr [rsp], -262145
    popfq
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    push r12
    /* Ten spills precede the complete architectural five-word frame. */
    lea rdi, [rsp + 80]
    mov r12, rsp
    and rsp, -16
    call bnix_ap_boot_timer_irq
    mov rsp, r12
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    iretq

.global bnix_ap_boot_timer_spurious
bnix_ap_boot_timer_spurious:
    /* A local APIC spurious vector does not require EOI. */
    iretq
