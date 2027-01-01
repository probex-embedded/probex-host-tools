/* SPDX-License-Identifier: BSD-3-Clause */
.syntax unified
.arm
.section .entry,"ax",%progbits
.global _start
.type _start,%function
_start:
    /* The host checks System mode, IRQ/FIQ masks and cache state first. */
    ldr sp, =_stack_top
    bl loader_main
1:  b 1b
.size _start, .-_start
