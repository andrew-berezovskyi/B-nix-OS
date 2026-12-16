.section .rodata
.global bnix_native_boot_start
.global bnix_native_boot_end
bnix_native_boot_start:
    mov eax, {exit}
    xor edi, edi
    syscall
    ud2
bnix_native_boot_end:
