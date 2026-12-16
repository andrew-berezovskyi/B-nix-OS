/* Limine passes the x86 MP record in RDI under the loader mappings. */
.section .text
.global bnix_mp_enter
bnix_mp_enter:
    cli
    cld
    /* Reuse only the published kernel-owned payload, never the loader stack. */
    mov rdi, [rdi + 24]
    mov rsp, [rdi]
    pushfq
    and qword ptr [rsp], -262145 /* Clear AC. */
    popfq
    lgdt [rdi + 16]
    push 0x08
    lea rax, [rip + .Lap_segments]
    push rax
    retfq
.Lap_segments:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    xor eax, eax
    mov fs, ax
    mov gs, ax
    mov ax, 0x28
    ltr ax
    lidt [rdi + 26]
    call bnix_mp_main

.global bnix_mp_stop
bnix_mp_stop:
    cli
1:
    hlt
    jmp 1b
