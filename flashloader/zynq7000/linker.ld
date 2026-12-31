/* SPDX-License-Identifier: BSD-3-Clause */
ENTRY(_start)
MEMORY { code (rx) : ORIGIN = 0x4000, LENGTH = 32K }
SECTIONS {
    .text : {
        KEEP(*(.entry))
        *(.text*) *(.rodata*)
        . = ALIGN(4);
    } > code
    .state : { *(.bss*) *(COMMON) *(.data*) } > code
    ASSERT(SIZEOF(.state) == 0, "Loader must have no static mutable state")
    /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) *(.comment) *(.note*) }
    _mailbox = 0xc000;
    _stack_top = 0x10000;
    _data_buffer = 0x10000;
    _sector_buffer = 0x20000;
}
