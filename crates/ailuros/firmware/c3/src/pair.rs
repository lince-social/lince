//! Physical C3 target for two serial smart pods. The host cable can
//! never carry pod feedback. The assembly needs an external drive inhibit
//! chain with normally closed stop, hold-to-enable and pulse watchdog.
//! Pod firmware must discard expired BRIDGE packets independently, report
//! both unit identities and source its own encoder and thermal measurements.
#![no_std]
#![no_main]
mod configured;
use esp_hal::{
    gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull},
    main,
    rng::Rng,
    time::Instant,
    uart::{Config, Uart},
};
use lince_head_firmware::{
    local::{BAUD, BYTES, Contact, Decoder, Local},
    motion::Reason,
};
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop()
    }
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let pin_bridge_gate = peripherals.GPIO3; // output
    let pin_watchdog = peripherals.GPIO1; // output
    let pin_local_enable = peripherals.GPIO5; // input
    let pin_stop_chain = peripherals.GPIO4; // input
    let pin_serial_rx = peripherals.GPIO6; // input
    let pin_serial_tx = peripherals.GPIO7; // output
    let pin_pod_rx = peripherals.GPIO0; // input
    let pin_pod_tx = peripherals.GPIO10; // output
    let mut gate = Output::new(pin_bridge_gate, Level::Low, OutputConfig::default());
    let mut alive = Output::new(pin_watchdog, Level::Low, OutputConfig::default());
    let enable = Input::new(pin_local_enable, InputConfig::default().with_pull(Pull::Up));
    let stop = Input::new(pin_stop_chain, InputConfig::default().with_pull(Pull::Up));
    let Some(config) = configured::PROFILE else {
        loop {
            core::hint::spin_loop()
        }
    };
    let rng = Rng::new();
    let nonce = (u64::from(rng.random()) << 32) | u64::from(rng.random());
    let Some(mut board) = Local::new(config, nonce) else {
        loop {
            core::hint::spin_loop()
        }
    };
    let mut host = Uart::new(peripherals.UART1, Config::default().with_baudrate(BAUD))
        .unwrap()
        .with_rx(pin_serial_rx)
        .with_tx(pin_serial_tx);
    let mut pods = Uart::new(peripherals.UART0, Config::default().with_baudrate(BAUD))
        .unwrap()
        .with_rx(pin_pod_rx)
        .with_tx(pin_pod_tx);
    let mut operator = Decoder::new();
    let mut samples = Decoder::new();
    let mut tx = [0; BYTES];
    let mut pos = BYTES;
    let mut reply = [0; BYTES];
    let mut sent = BYTES;
    let mut pulse = false;
    loop {
        let pins = Contact {
            enable: enable.is_low(),
            stop: stop.is_high(),
        };
        let now = Instant::now()
            .duration_since_epoch()
            .as_micros()
            .saturating_mul(1000);
        board.poll(now, pins);
        if !board.gate() {
            gate.set_low()
        }
        let mut byte = [0; 1];
        match pods.read_buffered(&mut byte) {
            Ok(1) => {
                if let Some(frame) = samples.push(byte[0]) {
                    board.telemetry(now, frame)
                }
            }
            Err(_) => board.stop(now, Reason::MissingSensor),
            _ => {}
        }
        match host.read_buffered(&mut byte) {
            Ok(1) => {
                if let Some(frame) = operator.push(byte[0]) {
                    let result = board.operator(now, frame, pins);
                    if sent == BYTES {
                        reply = result.frame();
                        sent = 0
                    } else {
                        board.stop(now, Reason::LinkLost)
                    }
                }
            }
            Err(_) => board.stop(now, Reason::LinkLost),
            _ => {}
        }
        if board.due(now) {
            if pos < BYTES {
                board.stop(now, Reason::Watchdog)
            }
            tx = board.step(now, pins).frame();
            pos = 0;
            pulse = !pulse;
            if pulse {
                alive.set_high()
            } else {
                alive.set_low()
            }
        }
        if pos < BYTES && pods.write_ready() {
            if matches!(pods.write(&tx[pos..pos + 1]), Ok(1)) {
                pos += 1
            } else {
                board.stop(now, Reason::LinkLost)
            }
        }
        if sent < BYTES && host.write_ready() {
            if matches!(host.write(&reply[sent..sent + 1]), Ok(1)) {
                sent += 1
            } else {
                board.stop(now, Reason::LinkLost)
            }
        }
        if board.gate() && !stop.is_high() && enable.is_low() {
            gate.set_high()
        } else {
            gate.set_low()
        }
    }
}
