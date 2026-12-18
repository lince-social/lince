/* The Laboratory memory map of crates/laboratory/src/firmware_mcu.rs: code in flash at
   0x42000000, the stack in SRAM at 0x3fc80000. The program has no initialised data, so
   nothing is copied at reset; `.data` must stay empty. */
ENTRY(_start)
MEMORY
{
  FLASH (rx) : ORIGIN = 0x42000000, LENGTH = 64K
  RAM (rw)   : ORIGIN = 0x3fc80000, LENGTH = 8K
}
SECTIONS
{
  .text : { KEEP(*(.text.start)) *(.text .text.*) } > FLASH
  .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } > FLASH
  .data : { *(.data .data.* .sdata .sdata.*) } > RAM
  .bss (NOLOAD) : { *(.bss .bss.* .sbss .sbss.*) } > RAM
  /DISCARD/ : { *(.eh_frame .eh_frame.*) }
}
ASSERT(SIZEOF(.data) == 0, "bench_firmware has no initialised data to copy at reset")
