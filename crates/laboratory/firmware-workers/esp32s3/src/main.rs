//! Offline Xtensa LX7 worker. No virtual AP, host devices, web console,
//! host networking or debugger sockets. Input crosses the sealed M8 channel.
use esp_soc::{SocBus as _, observers::Breakpoints};
use esp32s3::{Machine, Stop, bus::SocBus, periph::CPU_HZ};
use lince_laboratory::esp32s3::{METHOD, Observation, Schedule};
use lince_worker::child::{Method, main_with};

fn checkpoint(m: &Machine) -> String {
    let mut h = blake3::Hasher::new();
    for core in &m.cores {
        for word in [
            core.pc,
            core.ps,
            core.windowbase,
            core.windowstart,
            core.ccount,
        ]
        .into_iter()
        .chain(core.ar.iter().copied())
        {
            h.update(&word.to_le_bytes());
        }
        h.update(&core.insn_count.to_le_bytes());
    }
    h.update(&m.bus.cycles.to_le_bytes());
    h.update(&m.bus.sram);
    h.update(&m.bus.psram);
    h.update(&m.bus.rtc_fast);
    h.update(&m.bus.rtc_slow);
    h.update(&m.bus.flash);
    h.update(&m.bus.gpio_input().to_le_bytes());
    h.update(&m.console.all);
    h.finalize().to_hex().to_string()
}

fn run(input: &[u8], params: &[u8]) -> Result<Vec<u8>, String> {
    if params.len() > 16384 {
        return Err("Oversized MCU schedule".into());
    }
    let plan: Schedule = serde_json::from_slice(params).map_err(|e| e.to_string())?;
    let (rom, flash) = plan.validate(input)?;
    let mac = [0x02, 0, 0, 0, 0, plan.device];
    let mut m = Machine::new(mac, SocBus::new(8 << 20, 2 << 20, mac));
    m.console.mask = 0;
    m.console.capture = true;
    m.vq_max = 0;
    m.bb_max = 0;
    m.load_rom(rom)?;
    m.write_flash(0, flash)?;
    m.boot_rom();
    let mut result = None;
    for (index, s) in plan.steps.iter().enumerate() {
        if s.reset {
            m.reboot();
        }
        if !m.bus.adc_set_raw(1, s.adc1) {
            return Err("ADC1 input not available".into());
        }
        m.bus.gpio_set_input(3, s.gpio3);
        let trace = m.start_gpio_trace(512, &[]);
        if let Some(pc) = s.breakpoint {
            m.add_observer(Box::new(Breakpoints { pcs: vec![pc] }));
        }
        m.quantum = if s.single { 1 } else { 64 };
        m.max_cycles = m.bus.cycles.checked_add(s.cycles).ok_or("clock overflow")?;
        let stop = match m.run(if s.single { 1 } else { s.cycles }) {
            Stop::MaxInsns => "scheduling budget".into(),
            Stop::Halted if m.bus.cycles >= m.max_cycles => "cycle limit".into(),
            Stop::Breakpoint(pc) => format!("breakpoint 0x{pc:08x}"),
            Stop::SwReset => "firmware requested reset".into(),
            other => return Err(format!("S3 stopped at slice {} · {other:?}", index + 1)),
        };
        if s.breakpoint.is_some() {
            m.remove_observer("breakpoints");
        }
        m.stop_gpio_trace();
        m.drain_console();
        let check = checkpoint(&m);
        if let Some(expected) = plan.checkpoints.get(index) {
            if *expected != check {
                return Err(format!("Checkpoint {} diverged during replay", index + 1));
            }
            continue;
        }
        let t = trace.lock().map_err(|_| "GPIO trace unavailable")?;
        result = Some(Observation {
            checkpoint: check,
            cycles: m.bus.cycles,
            retired: m.insns(),
            clock_hz: CPU_HZ,
            pc: std::array::from_fn(|i| m.cores[i].pc),
            registers: std::array::from_fn(|i| std::array::from_fn(|j| m.cores[i].get_ar(j as u8))),
            resets: m.reboots,
            interrupts: m.interrupts,
            serial_bytes: m.console.all.len(),
            ram_hash: blake3::hash(&m.bus.sram).to_hex().to_string(),
            flash_hash: blake3::hash(&m.bus.flash).to_hex().to_string(),
            edges: t.edges().map(|e| (e.cycle, e.pin, e.level)).collect(),
            dropped: t.dropped(),
            stop,
        });
    }
    serde_json::to_vec(&result.ok_or("Empty run")?).map_err(|e| e.to_string())
}
fn main() -> std::process::ExitCode {
    main_with(&[Method { name: METHOD, run }])
}
