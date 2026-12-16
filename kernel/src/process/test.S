/* Relocation-free Ring 3 fixtures for the native syscall ABI. */
.section .rodata
.macro fixture name
    .global bnix_native_\name\()_start
    .global bnix_native_\name\()_end
bnix_native_\name\()_start:
.endm
.macro emit_exit status
    mov eax, {exit}
    mov edi, \status
    syscall
    ud2
.endm
.macro expect_write address, count, expected, handle={console}
    mov eax, {write}
    mov edi, \handle
    movabs rsi, \address
    mov edx, \count
    syscall
    cmp rax, \expected
    jne .Lnative_failure
.endm

fixture calls
    expect_write 0, 1, {bad_address}
    expect_write 0xffffffff80000000, 1, {bad_address}
    expect_write 0x0000800000000000, 1, {bad_address}
    expect_write -2, 4, {bad_address}
    expect_write {gap}-2, 4, {bad_address}
    expect_write {data}, 257, {bad_argument}
    expect_write {data}, 1, {bad_handle}, 2
    /* VM-only sleep remains unavailable to the ordinary native syscall case. */
    mov eax, {sleep}
    mov edi, 1
    syscall
    cmp rax, {not_implemented}
    jne .Lnative_failure

    mov r8d, 0x1234
    mov r9d, 0x9876
    mov r10d, 0x4567
    mov r12, rsp
    std
    expect_write {cross}, 15, 15
    cmp r8d, 0x1234
    jne .Lnative_failure
    cmp r9d, 0x9876
    jne .Lnative_failure
    cmp r10d, 0x4567
    jne .Lnative_failure
    cmp rsp, r12
    jne .Lnative_failure
    pushfq
    pop rbx
    test ebx, 0x7700
    jne .Lnative_failure
    emit_exit 42
.Lnative_failure:
    emit_exit 99
bnix_native_calls_end:

fixture fault
    mov eax, {gap}
    mov rax, [rax]
    emit_exit 99
bnix_native_fault_end:

fixture ud
    ud2
bnix_native_ud_end:

fixture bad_stack
    movabs rsp, 0x0000800000000000
    /* VM-only sleep remains unavailable to the ordinary native syscall case. */
    mov eax, {sleep}
    mov edi, 1
    syscall
    ud2
bnix_native_bad_stack_end:

fixture sibling
    mov eax, {data}
    cmp byte ptr [rax], 0x7b
    jne .Lsibling_failure
    emit_exit 23
.Lsibling_failure:
    emit_exit 99
bnix_native_sibling_end:
