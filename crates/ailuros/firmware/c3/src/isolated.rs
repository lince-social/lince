//! Isolated ESP32-C3 bench target. The fixture's disconnect contact must
//! pull the isolation input low. UART1 is the only output peripheral.
#![no_std]
#![no_main]
use esp_hal::{
    gpio::{Input, InputConfig, Pull},
    main,
    time::Instant,
    uart::{Config, Uart},
};
use lince_head_firmware::loopback::{Controller, Receiver};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop()
    }
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let pin_sim_rx = peripherals.GPIO6; // input
    let pin_sim_tx = peripherals.GPIO7; // output
    let pin_isolated = peripherals.GPIO4; // input
    let mut serial = Uart::new(peripherals.UART1, Config::default())
        .unwrap()
        .with_rx(pin_sim_rx)
        .with_tx(pin_sim_tx);
    let isolated = Input::new(pin_isolated, InputConfig::default().with_pull(Pull::Up));
    let mut control = Controller::default();
    let mut incoming = Receiver::new();
    let mut byte = [0; 1];
    loop {
        control.poll(
            Instant::now().duration_since_epoch().as_micros(),
            isolated.is_low(),
        );
        if !matches!(serial.read_buffered(&mut byte), Ok(1)) {
            continue;
        }
        let Some(sample) = incoming.request(byte[0]) else {
            continue;
        };
        let now = Instant::now().duration_since_epoch().as_micros();
        let Some(response) = control.tick(sample, now, isolated.is_low()) else {
            continue;
        };
        let frame = response.bytes();
        let mut written = 0;
        while written < frame.len() {
            match serial.write(&frame[written..]) {
                Ok(0) | Err(_) => break,
                Ok(count) => written += count,
            }
        }
    }
}
