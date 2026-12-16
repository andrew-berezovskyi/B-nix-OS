/* Supervisor scratch is owned exclusively by the designated AP. */
.section .bss
.balign 8
.Lsaved_rsp:
    .quad 0
.Lsaved_root:
    .quad 0

.section .text
.global bnix_ap_ring3_enter
bnix_ap_ring3_enter:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    mov [rip + .Lsaved_rsp], rsp
    mov rax, cr3
    mov [rip + .Lsaved_root], rax
    mov cr3, rdx
    push {user_ss}
    push rsi
    push 2
    push {user_cs}
    push rdi
    xor eax, eax
    xor ebx, ebx
    xor ecx, ecx
    xor edx, edx
    xor esi, esi
    xor edi, edi
    xor ebp, ebp
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    xor r11d, r11d
    xor r12d, r12d
    xor r13d, r13d
    xor r14d, r14d
    xor r15d, r15d
    iretq

.global bnix_ap_ring3_gate
bnix_ap_ring3_gate:
    cld
    pushfq
    and qword ptr [rsp], -262145 /* clear AC without touching the saved user frame */
    popfq
    mov rdi, rsp
    mov rsi, rax
    and rsp, -16
    call bnix_ap_ring3_verify
    mov rdx, [rip + .Lsaved_root]
    mov cr3, rdx
    mov rsp, [rip + .Lsaved_rsp]
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

.section .rodata
.global bnix_ap_ring3_code
bnix_ap_ring3_code:
    mov eax, {token}
    push rax
    int {vector}
.global bnix_ap_ring3_after_gate
bnix_ap_ring3_after_gate:
    ud2
.global bnix_ap_ring3_end
bnix_ap_ring3_end:

.global bnix_ap_queue_code
bnix_ap_queue_code:
    mov eax, [rsp]
    lea eax, [rax + {token}]
    push rax
    int {vector}
.global bnix_ap_queue_after_gate
bnix_ap_queue_after_gate:
    ud2
.global bnix_ap_queue_end
bnix_ap_queue_end:
