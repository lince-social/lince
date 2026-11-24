//! P0 calibration: measures on this machine the unit costs the interface rendering architecture depends on
//! (`.agents/reports/interface-architecture/04-tuned-architecture.md` §5, `04d` §7).
//!
//! ```text
//! calibration list                               names of all test groups
//! calibration run [options]                      run tests, write one JSON file
//!     --only a,b        run only tests whose name contains one of these substrings
//!     --skip a,b        skip tests whose name contains one of these substrings
//!     --load 0,1,4      CPU-heavy threads spinning during the GPU tests (one result set per value)
//!     --repeats N       run every test N times inside the run (default 3); the summary reports median and spread
//!     --budget-secs N   do not start a further repeat that would end later than N seconds after the start
//!     --reps N          repetitions per data point after warm-up (default 40)
//!     --warmup N        discarded submissions per data point (default 8)
//!     --min-ms X        smallest pass of a size sweep takes at least this much GPU time (default 2.5)
//!     --settle-secs N   wait after starting the CPU load before measuring (default 20)
//!     --warm-ms X       continuous submission before every data point, for the GPU clock to settle (default 150)
//!     --load-mem-mib N  each CPU-heavy thread also walks N MiB of memory (competes for the shared cache; default 0)
//!     --out FILE        JSON output (default calibration-results.json)
//!     --dump-dir DIR    write PNGs of what each test drew (development aid)
//!     --validate        enable VK_LAYER_KHRONOS_validation (development only; never for reported numbers)
//!     --quick           5 repetitions, short passes: smoke test only
//!     --font PATH       font file (default institute/assets/fonts/Lato/Lato-Regular.ttf)
//!     --physics-bins DIR  directory with the calibration-physics-* binaries (default: next to this binary)
//!     --physics-only TEXT run only the physics scenarios whose id (engine/lock/bodies) contains TEXT
//! calibration merge OUT IN...                    merge result files of separate batches into one
//! ```

#![recursion_limit = "512"]

mod env;
mod font;
mod gpu;
mod load;
mod report;
mod stats;
mod textcpu;

use report::Cfg;
use serde_json::{Value, json};
use std::path::PathBuf;

const GROUPS: &[(&str, &str)] = &[
    ("platform", "device facts: version, features, limits, extensions, modifiers (not timed)"),
    ("fill/", "fill rate per fragment class; 8-bit, sRGB and half-float targets; scan-out tilings"),
    ("fill_4k/", "a few fill classes on a 3840x2160 target (larger than the last-level cache)"),
    ("text/", "exact atlas, ladder atlas and curve text over the same pages at 8, 14, 28, 56 ppem"),
    ("vertex/", "instanced quads with table loads: prims per millisecond"),
    ("mdi/", "multi-draw indirect: cost per sub-draw"),
    ("copy/", "vkCmdCopyBuffer with 1 and 8 regions"),
    ("blur/", "blur tap and full separable blur at radius 12 and 24"),
    ("splat/", "Gaussian splats: vertex rate and fragment rate into a half-size target"),
    ("world/", "reduced lit shader fill rate; triangles per millisecond"),
    ("user/", "generated user shader at the bound of 4,096 expressions"),
    ("pacing/", "the same pass at 60 Hz with idle gaps: GPU clock behaviour at low duty"),
    ("cpu/shape", "HarfRust and Parley shaping per glyph"),
    ("cpu/raster", "glyph raster per glyph per bin at 12, 16, 20 ppem"),
    ("physics", "rapier rigid-body step (runs the calibration-physics binaries)"),
];

fn parse_list(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("list") => {
            for (name, what) in GROUPS {
                println!("{name:<12} {what}");
            }
        }
        Some("run") => run(&args[2..]),
        Some("merge") => merge(&args[2..]),
        _ => {
            eprintln!("usage: calibration list | run [options] | merge OUT IN...   (see the top of src/main.rs)");
            std::process::exit(2);
        }
    }
}

fn run(args: &[String]) {
    let mut cfg = Cfg {
        reps: 40,
        warmup: 8,
        min_ms: 2.5,
        dump_dir: None,
        load_threads: 0,
        quick: false,
        font_path: font::DEFAULT_FONT.to_string(),
        only: Vec::new(),
        skip: Vec::new(),
        validate: false,
        physics_bin_dir: None,
        physics_only: None,
    };
    let mut loads = vec![0usize];
    let mut out_path = PathBuf::from("calibration-results.json");
    let mut settle_secs = 20u64;
    let mut warm_ms = 150.0f64;
    let mut load_mem_mib = 0usize;
    let mut repeats = 3usize;
    let mut budget_secs = f64::INFINITY;
    let run_start = std::time::Instant::now();
    let mut i = 0;
    let value = |i: &mut usize| -> String {
        *i += 1;
        args.get(*i).cloned().unwrap_or_else(|| {
            eprintln!("missing value for {}", args[*i - 1]);
            std::process::exit(2)
        })
    };
    while i < args.len() {
        match args[i].as_str() {
            "--only" => cfg.only = parse_list(&value(&mut i)),
            "--skip" => cfg.skip = parse_list(&value(&mut i)),
            "--load" => loads = parse_list(&value(&mut i)).iter().map(|s| s.parse().expect("--load takes numbers")).collect(),
            "--reps" => cfg.reps = value(&mut i).parse().expect("--reps"),
            "--repeats" => repeats = value(&mut i).parse().expect("--repeats"),
            "--budget-secs" => budget_secs = value(&mut i).parse().expect("--budget-secs"),
            "--warmup" => cfg.warmup = value(&mut i).parse().expect("--warmup"),
            "--min-ms" => cfg.min_ms = value(&mut i).parse().expect("--min-ms"),
            "--settle-secs" => settle_secs = value(&mut i).parse().expect("--settle-secs"),
            "--warm-ms" => warm_ms = value(&mut i).parse().expect("--warm-ms"),
            "--load-mem-mib" => load_mem_mib = value(&mut i).parse().expect("--load-mem-mib"),
            "--out" => out_path = PathBuf::from(value(&mut i)),
            "--dump-dir" => cfg.dump_dir = Some(PathBuf::from(value(&mut i))),
            "--font" => cfg.font_path = value(&mut i),
            "--physics-bins" => cfg.physics_bin_dir = Some(PathBuf::from(value(&mut i))),
            "--physics-only" => cfg.physics_only = Some(value(&mut i)),
            "--validate" => cfg.validate = true,
            "--quick" => {
                cfg.quick = true;
                repeats = 1;
                cfg.reps = 5;
                cfg.warmup = 2;
                cfg.min_ms = 1.0;
            }
            other => {
                eprintln!("unknown option {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let started = env::snapshot();
    println!(
        "calibration: {} repeats x {} reps, warmup {}, min pass {} ms; loadavg {:.2}; other cargo {} rustc {}; busiest: {}",
        repeats, cfg.reps, cfg.warmup, cfg.min_ms, started["loadavg_1"], started["cargo_processes"], started["rustc_processes"],
        started["ambient"]["top_cpu"].as_array().map(|a| a.iter().take(4).map(|p| format!("{} {:.0}%", p["command"].as_str().unwrap_or("?"), p["cpu_pct"].as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(", ")).unwrap_or_default()
    );
    let mut result_sets: Vec<Value> = Vec::new();
    let mut platform = Value::Null;
    let mut scene = Value::Null;
    let mut pipeline_ms = Value::Null;

    let gpu_groups = ["platform", "fill/", "fill_4k/", "text/", "vertex/", "mdi/", "copy/", "blur/", "splat/", "world/", "user/", "pacing/"];
    let wants_gpu = gpu_groups.iter().any(|g| cfg.wants_group(g));
    if wants_gpu {
        let gpu = match gpu::Gpu::new(cfg.validate) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("cannot initialise Vulkan: {e}");
                std::process::exit(1);
            }
        };
        println!(
            "device: {} | timestampPeriod {} ns, valid bits {} | GT clock readable: {}",
            gpu.device_name(),
            gpu.ts_period_ns,
            gpu.ts_valid_bits,
            gpu.gt.available()
        );
        gpu.warm_ms.set(if cfg.quick { 30.0 } else { warm_ms });
        if cfg.wants("platform") {
            platform = gpu::platform::facts(&gpu);
        }
        let mut suite = gpu::Suite::new(&gpu);
        for &threads in &loads {
            cfg.load_threads = threads;
            let spinners = if threads > 0 {
                println!("── starting {threads} CPU-heavy thread(s); settling {settle_secs} s ──");
                let s = load::Spinners::start_with_memory(threads, load_mem_mib);
                std::thread::sleep(std::time::Duration::from_secs(settle_secs));
                Some(s)
            } else {
                None
            };
            // The ambient record (what else uses the CPU and the GPU) is part of every snapshot.
            let env_before = env::snapshot();
            let t0 = std::time::Instant::now();
            let mut results: Vec<Value> = Vec::new();
            let mut repeat_env: Vec<Value> = Vec::new();
            let mut longest = 0.0f64;
            for repeat in 0..repeats {
                if repeat > 0 && run_start.elapsed().as_secs_f64() + longest > budget_secs {
                    println!("── time budget of {budget_secs} s: repeat {} of {repeats} not started ──", repeat + 1);
                    break;
                }
                println!(
                    "── GPU tests with {threads} CPU-heavy thread(s), repeat {} of {repeats}; GPU idle share before: {} ──",
                    repeat + 1,
                    env_before["ambient"]["gpu_rc6_fraction"]
                );
                let first = results.len();
                let t_rep = std::time::Instant::now();
                scene = suite.run(&cfg, &mut results);
                for r in &mut results[first..] {
                    r["repeat"] = json!(repeat);
                }
                let mut b = env::brief();
                b["repeat"] = json!(repeat);
                b["seconds"] = json!(t_rep.elapsed().as_secs_f64());
                longest = longest.max(t_rep.elapsed().as_secs_f64());
                println!("── repeat {} took {:.0} s ──", repeat + 1, t_rep.elapsed().as_secs_f64());
                repeat_env.push(b);
            }
            let env_after = env::snapshot();
            let spin_iterations = spinners.map(|s| s.stop());
            result_sets.push(json!({
                "kind": "gpu", "quick": cfg.quick, "load_threads": threads, "load_mem_mib_per_thread": if threads > 0 { load_mem_mib } else { 0 },
                "settle_secs": if threads > 0 { settle_secs } else { 0 },
                "duration_s": t0.elapsed().as_secs_f64(), "spinner_iterations": spin_iterations,
                "repeats": repeat_env.len(), "repeats_requested": repeats, "repeat_env": repeat_env,
                "env_before": env_before, "env_after": env_after, "results": results,
            }));
        }
        // Per label: every vkCreateGraphicsPipelines call of this run, in order (cold-cache compile time when
        // the run was started with MESA_SHADER_CACHE_DISABLE=true).
        let times = gpu.pipeline_times.borrow();
        let mut by_label = serde_json::Map::new();
        for (label, ms) in times.iter() {
            by_label.entry(label.clone()).or_insert_with(|| json!([])).as_array_mut().unwrap().push(json!(ms));
        }
        pipeline_ms = Value::Object(by_label);
    }

    cfg.load_threads = 0;
    let cpu_groups = ["cpu/shape", "cpu/raster", "physics"];
    if cpu_groups.iter().any(|g| cfg.wants_group(g)) {
        let env_before = env::snapshot();
        let t0 = std::time::Instant::now();
        let mut results: Vec<Value> = Vec::new();
        let mut repeat_env: Vec<Value> = Vec::new();
        // The physics binaries repeat inside themselves (three measured windows per scenario), so they run once.
        let text_repeats = if cfg.wants_group("cpu/shape") || cfg.wants_group("cpu/raster") { repeats } else { 1 };
        let mut longest = 0.0f64;
        for repeat in 0..text_repeats {
            if repeat > 0 && run_start.elapsed().as_secs_f64() + longest > budget_secs {
                println!("── time budget of {budget_secs} s: repeat {} of {text_repeats} not started ──", repeat + 1);
                break;
            }
            println!("── CPU tests, repeat {} of {text_repeats} ──", repeat + 1);
            let first = results.len();
            let t_rep = std::time::Instant::now();
            textcpu::run_all(&cfg, &mut results, repeat == 0);
            for r in &mut results[first..] {
                if r["group"] != "physics" {
                    r["repeat"] = json!(repeat);
                }
            }
            let mut b = env::brief();
            b["repeat"] = json!(repeat);
            b["seconds"] = json!(t_rep.elapsed().as_secs_f64());
            longest = longest.max(t_rep.elapsed().as_secs_f64());
            println!("── repeat {} took {:.0} s ──", repeat + 1, t_rep.elapsed().as_secs_f64());
            repeat_env.push(b);
        }
        let env_after = env::snapshot();
        result_sets.push(json!({
            "kind": "cpu", "quick": cfg.quick, "load_threads": 0, "duration_s": t0.elapsed().as_secs_f64(),
            "repeats": repeat_env.len(), "repeats_requested": text_repeats, "repeat_env": repeat_env,
            "env_before": env_before, "env_after": env_after, "results": results,
        }));
    }

    // The ambient conditions at the end of the batch, with nothing of ours running any more.
    let ended = env::snapshot();
    let doc = json!({
        "schema": "lince-calibration/1",
        "run_seconds": run_start.elapsed().as_secs_f64(),
        "pipeline_creation_ms": pipeline_ms,
        "command_line": args,
        "config": { "reps": cfg.reps, "repeats": repeats, "warmup": cfg.warmup, "min_ms": cfg.min_ms, "warm_ms": warm_ms, "quick": cfg.quick, "validate": cfg.validate, "font": cfg.font_path,
                    "vk_loader_layers_disable": std::env::var("VK_LOADER_LAYERS_DISABLE").ok(), "intel_debug": std::env::var("INTEL_DEBUG").ok(),
                    "mesa_shader_cache_disable": std::env::var("MESA_SHADER_CACHE_DISABLE").ok(), "load_mem_mib_per_thread": load_mem_mib },
        "machine": env::machine(),
        "env_at_start": started,
        "env_at_end": ended,
        "platform": platform,
        "scene": scene,
        "result_sets": result_sets,
    });
    // Compact on purpose: the file holds every raw sample.
    std::fs::write(&out_path, serde_json::to_string(&doc).expect("serialise")).expect("write results");
    println!("results written to {}", out_path.display());
}

/// Merge the result files of separate batches. Result sets are concatenated; platform facts, scene description
/// and machine record are taken from the first file that has them; each file's own header is kept under "batches".
fn merge(args: &[String]) {
    if args.len() < 2 {
        eprintln!("usage: calibration merge OUT IN...");
        std::process::exit(2);
    }
    let mut sets: Vec<Value> = Vec::new();
    let mut batches: Vec<Value> = Vec::new();
    let mut platform = Value::Null;
    let mut scene = Value::Null;
    let mut machine = Value::Null;
    for path in &args[1..] {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
        let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("cannot parse {path}: {e}"));
        if platform.is_null() && !doc["platform"].is_null() {
            platform = doc["platform"].clone();
        }
        if scene.is_null() && !doc["scene"].is_null() {
            scene = doc["scene"].clone();
        }
        if machine.is_null() {
            machine = doc["machine"].clone();
        }
        let file = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned());
        if let Some(arr) = doc["result_sets"].as_array() {
            for s in arr {
                let mut s = s.clone();
                s["batch_file"] = json!(file);
                sets.push(s);
            }
        }
        batches.push(json!({
            "file": file, "command_line": doc["command_line"], "config": doc["config"], "run_seconds": doc["run_seconds"],
            "env_at_start": doc["env_at_start"], "env_at_end": doc["env_at_end"], "pipeline_creation_ms": doc["pipeline_creation_ms"],
        }));
    }
    let doc = json!({ "schema": "lince-calibration/1", "machine": machine, "platform": platform, "scene": scene, "batches": batches, "result_sets": sets });
    std::fs::write(&args[0], serde_json::to_string(&doc).expect("serialise")).expect("write merged results");
    println!("merged {} files, {} result sets into {}", args.len() - 1, doc["result_sets"].as_array().map(|a| a.len()).unwrap_or(0), args[0]);
}
