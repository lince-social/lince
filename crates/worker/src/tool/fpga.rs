//! Fixed design-only FPGA jobs. Circuit input is a read-only file. No
//! scripts, programming operations, cables or device nodes are accepted.
use super::{Adapter, Arg, Redistribute, Rights, STDERR, STDOUT, no_diagnostics, supported};
use crate::limits::{Limits, Requirement};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The reviewed Yosys and nextpnr packages embed CPython, even for a
/// script-free invocation. CPython imports encodings during startup. Locate
/// only the standard library beside the libpython the ELF loader selected.
/// Never search PATH, the builder's Python installation or an environment.
pub(super) fn python_runtime(loaded: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    loaded.iter().find_map(|file| {
        if file.file_name()? != "libpython3.13.so.1.0" {
            return None;
        }
        let lib = file.parent()?;
        let root = lib.parent()?;
        let (hash, patch) = root.file_name()?.to_str()?.split_once("-python3-3.13.")?;
        if root.parent()? != Path::new("/nix/store")
            || lib.file_name()? != "lib"
            || hash.len() != 32
            || !hash.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            || patch.is_empty()
            || !patch.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let scripts = lib.join("python3.13");
        let codec = scripts.join("encodings/__init__.py");
        if !codec.is_file() || codec.canonicalize().ok()? != codec {
            return None;
        }
        Some((root.to_owned(), scripts))
    })
}

pub const SYNTH: Adapter = Adapter {
    id: "yosys.synthesize",
    program: "yosys",
    reviewed: &["0.52", "0.62"],
    arguments: &[
        Arg::Word("-Q"),
        Arg::Word("-p"),
        // Both reviewed releases enable ABC9 independently. Select the
        // built-in gate-to-LUT path without spawning an ABC process.
        Arg::Word("synth_ice40 -top lince_top -noabc9 -noabc -json netlist.json"),
        Arg::Input("design.sv"),
    ],
    inputs: &["design.sv"],
    needs: &["Yosys iCE40 technology library"],
    runtime: &["/usr/share/yosys", "/usr/local/share/yosys"],
    stdout: STDOUT,
    stderr: STDERR,
    from_stdout: None,
    unsupported: supported,
    outputs: &["netlist.json"],
    max_output_bytes: 16 * 1024 * 1024,
    validate: |_, data| resources(data).map(|_| ()),
    diagnose: no_diagnostics,
    exit_code_violations: false,
    limits: Limits::CAD_KERNEL,
    requirement: Requirement::Confined,
    rights: Rights {
        licence: "ISC",
        redistribute: Redistribute::NotBundled,
        notes: "Use a locally reviewed Yosys build and review the rights to the target cell library separately.",
    },
    note: "Map lince_top to iCE40 cells using built-in LUT mapping. Timing and physical programming are separate.",
};

/// Count only actual top-level cell occurrences, excluding library definitions.
pub fn resources(bytes: &[u8]) -> Result<BTreeMap<String, usize>, String> {
    if bytes.len() as u64 > SYNTH.max_output_bytes {
        return Err("Netlist exceeds 16 MiB.".into());
    }
    let j: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid netlist · {e}"))?;
    let module = &j["modules"]["lince_top"];
    let ports = module["ports"]
        .as_object()
        .ok_or("Missing top-level ports.")?;
    if ports.is_empty() || ports.len() > 4096 {
        return Err("Invalid top port count.".into());
    }
    for v in ports.values() {
        if !matches!(v["direction"].as_str(), Some("input" | "output" | "inout"))
            || v["bits"]
                .as_array()
                .is_none_or(|b| b.is_empty() || b.len() > 4096)
        {
            return Err("Missing netlist port direction or bits.".into());
        }
    }
    let cells = module["cells"]
        .as_object()
        .ok_or("No cells in top module.")?;
    if cells.len() > 250_000 {
        return Err("Too many placed cell candidates.".into());
    }
    let mut counts = BTreeMap::new();
    for c in cells.values() {
        let k = c["type"]
            .as_str()
            .filter(|t| !t.is_empty() && t.len() <= 256)
            .ok_or("Cell has no type.")?;
        if !c["connections"].is_object() {
            return Err(format!("{k} lacks connections."));
        }
        *counts.entry(k.into()).or_default() += 1;
    }
    Ok(counts)
}

/// One pinned architecture, routing seed and thread count. Preserve a
/// timing miss as evidence and gate acceptance independently of exit status.
/// https://github.com/YosysHQ/nextpnr/blob/nextpnr-0.8/common/kernel/report.cc
pub const FREQUENCIES: &[&str] = &["12", "24", "25", "48", "50", "100"];
pub const TARGET: &str = "iCE40HX8K-CT256";
pub const ROUTE: Adapter = Adapter {
    id: "nextpnr.ice40",
    program: "nextpnr-ice40",
    reviewed: &["0.8", "0.10"],
    arguments: &[
        Arg::Word("--hx8k"),
        Arg::Word("--package"),
        Arg::Word("ct256"),
        Arg::Word("--seed"),
        Arg::Word("1"),
        Arg::Word("--threads"),
        Arg::Word("1"),
        Arg::Word("--json"),
        Arg::Input("netlist.json"),
        Arg::Word("--pcf"),
        Arg::Input("io.pcf"),
        Arg::Word("--freq"),
        Arg::Choice {
            name: "MHz",
            allowed: FREQUENCIES,
        },
        Arg::Word("--timing-allow-fail"),
        Arg::Word("--asc"),
        Arg::Output("routed.asc"),
        Arg::Word("--report"),
        Arg::Output("timing.json"),
    ],
    inputs: &["netlist.json", "io.pcf"],
    needs: &["nextpnr built with the iCE40 HX8K device database"],
    runtime: &[],
    outputs: &["routed.asc", "timing.json"],
    validate: |file, data| match file {
        "routed.asc" => routing(data),
        "timing.json" => timing(data).map(|_| ()),
        _ => Err("Unexpected FPGA implementation output.".into()),
    },
    rights: Rights {
        licence: "ISC",
        redistribute: Redistribute::NotBundled,
        notes: "Use a verified build with embedded IceStorm chip database. Review design and device data separately.",
    },
    note: "Pack, place and route the constrained HX8K. A budget miss remains visible and blocks adoption.",
    ..SYNTH
};
/// IceStorm f31c39cc2eadd0ab7f29f34becba1348ae9f8721, file conversion only.
pub const PACK: Adapter = Adapter {
    id: "icepack.bitstream",
    program: "icepack",
    reviewed: &["f31c39cc2eadd0ab7f29f34becba1348ae9f8721"],
    arguments: &[Arg::Input("routed.asc"), Arg::Output("design.bin")],
    inputs: &["routed.asc"],
    needs: &["IceStorm icepack converter and its system runtime libraries"],
    runtime: &[],
    outputs: &["design.bin"],
    max_output_bytes: 1 << 20,
    validate: |_, data| bitstream(data),
    rights: Rights {
        licence: "ISC",
        redistribute: Redistribute::NotBundled,
        notes: "The selected IceStorm conversion program runs offline. No cable or device access.",
    },
    note: "Convert routed ASCII to an uncompressed configuration image only.",
    ..SYNTH
};
pub fn routing(data: &[u8]) -> Result<(), String> {
    let s = std::str::from_utf8(data).map_err(|_| "Non-text routing result.")?;
    if data.len() > 16 << 20
        || !s.is_ascii()
        || s.contains('\0')
        || s.lines()
            .filter(|l| l.starts_with(".device "))
            .collect::<Vec<_>>()
            != [".device 8k"]
        || !s.lines().any(|l| l.starts_with(".logic_tile "))
        || !s.lines().any(|l| l.starts_with(".io_tile "))
    {
        return Err("Expected an HX8K routing result with logic and IO tiles.".into());
    }
    Ok(())
}
pub fn bitstream(data: &[u8]) -> Result<(), String> {
    if !(100_000..=1_048_576).contains(&data.len())
        || !data[..4096]
            .windows(4)
            .any(|v| v == [0x7e, 0xaa, 0x99, 0x7e])
    {
        return Err("Expected an uncompressed iCE40 configuration image with a sync word.".into());
    }
    Ok(())
}
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Timing {
    pub resources: BTreeMap<String, (u64, u64)>,
    pub frequencies: BTreeMap<String, (f64, f64)>,
    pub paths: Vec<(String, String, f64)>,
}
impl Timing {
    pub fn crossings(&self) -> Vec<String> {
        self.paths
            .iter()
            .filter_map(|(a, b, _)| {
                let (src, dst) = (a.split_once(' ')?.1, b.split_once(' ')?.1);
                (src != dst).then(|| format!("{a} → {b}"))
            })
            .collect()
    }
    pub fn margin(&self, mhz: u32) -> Result<f64, String> {
        if mhz == 0 || self.paths.is_empty() {
            return Err("A positive budget and a routed path are required.".into());
        }
        if self.frequencies.len() > 1 || !self.crossings().is_empty() {
            return Err("Review clock domain crossings independently.".into());
        }
        let target = 1000. / f64::from(mhz);
        let mut worst = 0.0_f64;
        for (src, dst, delay) in &self.paths {
            for end in [src, dst] {
                if end != "<async>"
                    && end
                        .split_once(' ')
                        .is_none_or(|(_, name)| !self.frequencies.contains_key(name))
                {
                    return Err(format!("Unconstrained clock on {end}."));
                }
            }
            worst = worst.max(*delay);
        }
        for &(constraint, achieved) in self.frequencies.values() {
            if (constraint - f64::from(mhz)).abs() > 0.001 {
                return Err("Clock constraint differs from the requested MHz.".into());
            }
            worst = worst.max(1000. / achieved)
        }
        Ok(target - worst)
    }
}
pub fn timing(bytes: &[u8]) -> Result<Timing, String> {
    if bytes.len() > 16 << 20 {
        return Err("Timing report exceeds 16 MiB.".into());
    }
    let j: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut report = Timing::default();
    let name = |s: &str| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control);
    for (kind, entry) in j["utilization"]
        .as_object()
        .ok_or("Missing resource table.")?
    {
        let used = entry["used"].as_u64().ok_or("Missing used count.")?;
        let total = entry["available"]
            .as_u64()
            .ok_or("Missing device capacity.")?;
        if !name(kind) || used > total || report.resources.len() >= 1024 {
            return Err("Invalid or excessive resource table.".into());
        }
        report.resources.insert(kind.clone(), (used, total));
    }
    if !report.resources.values().any(|v| v.0 > 0) {
        return Err("No occupied resources in this route.".into());
    }
    for (clock, entry) in j["fmax"].as_object().ok_or("Missing clock table.")? {
        let mhz = |field: &str| {
            entry[field]
                .as_f64()
                .filter(|x| x.is_finite() && *x > 0.)
                .ok_or("Invalid clock rate.")
        };
        if !name(clock) || report.frequencies.len() >= 128 {
            return Err("Invalid clock table.".into());
        }
        report
            .frequencies
            .insert(clock.clone(), (mhz("constraint")?, mhz("achieved")?));
    }
    for path in j["critical_paths"]
        .as_array()
        .ok_or("Missing critical paths.")?
    {
        let endpoint = |key: &str| {
            path[key]
                .as_str()
                .filter(|v| {
                    name(v)
                        && (*v == "<async>"
                            || v.starts_with("posedge ")
                            || v.starts_with("negedge "))
                })
                .map(str::to_owned)
                .ok_or("Invalid clock endpoint.")
        };
        let segments = path["path"].as_array().ok_or("Missing delay segments.")?;
        if segments.is_empty() || segments.len() > 100000 || report.paths.len() >= 4096 {
            return Err("Invalid critical path count.".into());
        }
        let mut delay = 0.;
        for s in segments {
            let value = s["delay"]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or("Invalid segment delay.")?;
            if value < 0. && s["type"].as_str() != Some("setup") {
                return Err("Negative interconnect delay.".into());
            }
            delay += value
        }
        if !delay.is_finite() || delay < 0. {
            return Err("Invalid path delay.".into());
        }
        report
            .paths
            .push((endpoint("from")?, endpoint("to")?, delay));
    }
    Ok(report)
}
