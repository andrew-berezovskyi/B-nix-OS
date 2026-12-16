/* Dedicated CPL0-only xAPIC probe gate. Preserve the interrupted AP context. */
.section .text
.global bnix_apic_probe_gate
bnix_apic_probe_gate:
    cld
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
    /* The saved CS and flags follow the ten spilled registers and RIP. */
    mov rdi, [rsp + 88]
    mov rsi, [rsp + 96]
    mov r12, rsp
    and rsp, -16
    call bnix_apic_probe_irq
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

.global bnix_apic_spurious_gate
bnix_apic_spurious_gate:
    /* Architectural spurious interrupts require no EOI. */
    iretq
