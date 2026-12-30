/* Private CPL0 AP windows. Only the guarded successor may sleep. */
.section .text
.global bnix_ap_boot_timer_window
bnix_ap_boot_timer_window:
    sti
    nop
.global bnix_ap_boot_timer_resume
bnix_ap_boot_timer_resume:
    cli
    ret

.global bnix_ap_boot_idle_window
bnix_ap_boot_idle_window:
    /* A verified, live and independently vectored deadline is mandatory.
       STI's interrupt shadow includes HLT even for an already pending IPI. */
    sti
    hlt
.global bnix_ap_boot_idle_resume
bnix_ap_boot_idle_resume:
    cli
    ret

.macro bnix_private_gate name, vector
.global \name
\name:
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
    mov esi, \vector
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

.endm

bnix_private_gate bnix_ap_boot_timer_gate, {timer}
bnix_private_gate bnix_ap_boot_wake_gate, {directed}
bnix_private_gate bnix_ap_boot_repeat_gate, {repeat}
bnix_private_gate bnix_ap_boot_alias_first_gate, {alias_first}
bnix_private_gate bnix_ap_boot_alias_second_gate, {alias_second}
bnix_private_gate bnix_ap_boot_watchdog_gate, {watchdog}
.purgem bnix_private_gate

.global bnix_ap_boot_timer_spurious
bnix_ap_boot_timer_spurious:
    /* A local APIC spurious vector does not require EOI. */
    iretq
