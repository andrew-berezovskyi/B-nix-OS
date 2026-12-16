/* Dedicated supervisor-only xAPIC park/wake sequence. */
.section .text
.global bnix_ap_wake_sleep
bnix_ap_wake_sleep:
    sti
    hlt
.global bnix_ap_wake_resume
bnix_ap_wake_resume:
    cli
    ret

.global bnix_ap_wake_gate
bnix_ap_wake_gate:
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
    lea rdi, [rsp + 80]
    mov r12, rsp
    and rsp, -16
    call bnix_ap_wake_interrupt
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
