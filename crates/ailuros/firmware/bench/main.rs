#![no_std]
#![no_main]

#[path = "../c3/src/sample.rs"]
mod sample;

const ADC0: *const u32 = 0x7ff0_0000 as *const u32;
const GPIO_OUT_W1TS: *mut u32 = 0x6000_4008 as *mut u32;
const GPIO_OUT_W1TC: *mut u32 = 0x6000_400c as *mut u32;
const GPIO_ENABLE_W1TS: *mut u32 = 0x6000_4024 as *mut u32;
const UART0: *mut u32 = 0x6000_0000 as *mut u32;
const OUTPUT: u32 = 1 << 2;
const HIGH_COUNTS: u16 = 2048;

const STACK_BYTES: usize = 1024;
static mut STACK: [u32; STACK_BYTES / 4] = [0; STACK_BYTES / 4];

core::arch::global_asm!(
    ".section .text.start, \"ax\"",
    ".global _start",
    "_start:",
    "la sp, {stack} + {bytes}",
    "j {main}",
    stack = sym STACK,
    bytes = const STACK_BYTES,
    main = sym main,
);

extern "C" fn main() -> ! {
    // SAFETY: fixed, aligned Laboratory register addresses; the emulator traps any other access.
    unsafe { GPIO_ENABLE_W1TS.write_volatile(OUTPUT) };
    let mut sequence: u16 = 0;
    loop {
        // SAFETY: `wfi` only yields to the bench; it touches no memory.
        unsafe { core::arch::asm!("wfi") };
        // SAFETY: as above.
        let raw = unsafe { ADC0.read_volatile() };
        let counts = u16::try_from(raw).unwrap_or(u16::MAX);
        let next = sequence.wrapping_add(1);
        match sample::sample(next, counts) {
            Some(bytes) => {
                sequence = next;
                for byte in bytes {
                    // SAFETY: as above.
                    unsafe { UART0.write_volatile(u32::from(byte)) };
                }
                let level = if counts >= HIGH_COUNTS {
                    GPIO_OUT_W1TS
                } else {
                    GPIO_OUT_W1TC
                };
                // SAFETY: as above.
                unsafe { level.write_volatile(OUTPUT) };
            }
            // SAFETY: as above.
            None => unsafe { GPIO_OUT_W1TC.write_volatile(OUTPUT) },
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
