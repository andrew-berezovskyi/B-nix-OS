/* Interfaces: System V AMD64 calling convention, hardware interrupt stacks. */

.section .data
.balign 8
.global bnix_gdt
bnix_gdt:
    .quad 0
    .quad 0x00af9b000000ffff /* Kernel 64-bit code. */
    .quad 0x00cf93000000ffff /* Kernel data. */
    .quad 0x00cff3000000ffff /* Ring 3 data. */
    .quad 0x00affb000000ffff /* Ring 3 64-bit code. */
bnix_tss_descriptor:
    .quad 0
    .quad 0
bnix_gdt_end:
bnix_gdtr:
    .word bnix_gdt_end - bnix_gdt - 1
    .quad bnix_gdt

.section .bss
.balign 16
.global bnix_idt
bnix_idt:
    .zero 4096
.balign 16
.global bnix_tss
.hidden bnix_tss
bnix_tss:
    .zero 104

.macro guarded_stack name, bytes
    .balign 4096
    .global bnix_\name\()_guard
bnix_\name\()_guard:
    .skip 4096
    .global bnix_\name\()_stack
bnix_\name\()_stack:
    .skip \bytes
    .global bnix_\name\()_stack_top
bnix_\name\()_stack_top:
.endm

guarded_stack bsp, 65536
guarded_stack rsp0, 16384
guarded_stack df, 16384
guarded_stack nmi, 16384
guarded_stack mc, 16384

.section .text
.global _start
_start:
    /* Enter Rust using a kernel-owned stack, with the SysV call alignment. */
    cli
    cld
    mov rdi, rsp
    lea rsp, [rip + bnix_bsp_stack_top]
    call bnix_kernel_main
    ud2

.global bnix_load_gdt
bnix_load_gdt:
    /* 64-bit TSS: RSP0 starts at byte 4, IST1 at 36, I/O map at 102. */
    lea rax, [rip + bnix_rsp0_stack_top]
    mov [rip + bnix_tss + 4], rax
    lea rax, [rip + bnix_df_stack_top]
    mov [rip + bnix_tss + 36], rax
    lea rax, [rip + bnix_nmi_stack_top]
    mov [rip + bnix_tss + 44], rax
    lea rax, [rip + bnix_mc_stack_top]
    mov [rip + bnix_tss + 52], rax
    mov word ptr [rip + bnix_tss + 102], 104

    lea rax, [rip + bnix_tss]
    mov word ptr [rip + bnix_tss_descriptor], 103
    mov word ptr [rip + bnix_tss_descriptor + 2], ax
    shr rax, 16
    mov byte ptr [rip + bnix_tss_descriptor + 4], al
    mov word ptr [rip + bnix_tss_descriptor + 5], 0x0089
    mov byte ptr [rip + bnix_tss_descriptor + 7], ah
    shr rax, 16
    mov dword ptr [rip + bnix_tss_descriptor + 8], eax

    lgdt [rip + bnix_gdtr]
    push 0x08
    lea rax, [rip + .Lgdt_loaded]
    push rax
    retfq
.Lgdt_loaded:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov ax, 0x28
    ltr ax
    ret

.macro exception vector
.Lvector\vector:
    /* CPU pushes error codes for these vectors. Normalize the remaining frames. */
    .if (\vector != 8) && (\vector != 10) && (\vector != 11) && (\vector != 12) && (\vector != 13) && (\vector != 14) && (\vector != 17) && (\vector != 21) && (\vector != 29) && (\vector != 30)
        push 0
    .endif
    push \vector
    jmp .Lexception_common
.endm

.irp vector,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    exception \vector
.endr

.Lexception_common:
    cld
    /* Hardware entry preserves AC. Clear it before any Rust executes.
       This encoding also works before SMAP support has been detected. */
    pushfq
    and qword ptr [rsp], -262145
    popfq
    mov rdi, [rsp]
    mov rsi, [rsp + 8]
    mov rdx, [rsp + 16]
    mov rcx, rsp
    mov r8, [rsp + 24]
    and rsp, -16
    call bnix_exception
    ud2

.global bnix_timer_irq
bnix_timer_irq:
    /* The scheduler enables IF only inside its own Ring 3 continuations. */
    test byte ptr [rsp + 8], 3
    jnz bnix_preempt_user
    push rax
.if {vm_probe}
    cmp byte ptr [rip + BNIX_NESTED_IRQ_ARMED], 0
    je .Lirq0_unrecorded
    /* Saved RIP begins eight bytes above the scratch rax. Capture the
       hardware CPL0 frame before acknowledging this nested timer tick. */
    lea rax, [rsp + 8]
    mov [rip + BNIX_NESTED_IRQ_FRAME], rax
    mov rax, [rsp + 16]
    mov [rip + BNIX_NESTED_IRQ_CS], rax
    lock inc qword ptr [rip + BNIX_NESTED_IRQ_COUNT]
.Lirq0_unrecorded:
.endif
    lock inc qword ptr [rip + BNIX_PIT_TICKS]
    mov al, 0x20
    out 0x20, al
    pop rax
    iretq

.section .rodata
.balign 8
.global bnix_exception_vectors
bnix_exception_vectors:
.irp vector,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    .quad .Lvector\vector
.endr
