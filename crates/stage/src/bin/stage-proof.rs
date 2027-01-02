use lince_stage::gpu::{DeviceConfig, Gpu};
use lince_stage::host::nested::NestedOptions;
use lince_stage::proof::HostChoice;
use lince_stage::proof::scenarios::{self, Options};
use lince_stage::stage::{GlidePolicy, TextMode};
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!(
        "usage: stage-proof <idle|h1-synthetic|pan|typing|press|zoom|images|h2|startup|program|probe> [--host headless|nested|null] [--seconds N] [--records FILE] [--dump FILE.ppm] [--snap] [--items N] [--edges N] [--one-output] [--shadows] [--pack-summaries] [--hz N] [--text-mode auto|exact|ladder|curve|none] [--body-lines N] [--live-text] [--zoom Z] [--label-px N] [--fullscreen] [--validation] [--producer normal|slow] [--producers N] [--pointer HZ] [--pictures N:SIDE] [--no-grid] [--unpaced] [--program-size WxH|full] [--canvas idle|pan|h1] [--static-windows N] [--program-delay MS] [--program-callback-commit] [--parent-noise HZ] [--lean] [--h2-scale N] [--population N]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    if let Err(e) = lince_stage::gpu::driver_env::set_for_process() {
        eprintln!("stage-proof: the Stage's driver settings were not set: {e:?}");
    }
    lince_stage::gpu::freq::record_per_frame(true);
    let mut args = std::env::args().skip(1);
    let Some(scenario) = args.next() else {
        return usage();
    };
    let mut opts = Options::default();
    let mut nested = false;
    let mut null = false;
    let mut nested_opts = NestedOptions::default();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or_else(|| format!("{what} needs a value"));
        let parsed: Result<(), String> = (|| {
            match arg.as_str() {
                "--host" => match value("--host")?.as_str() {
                    "headless" => nested = false,
                    "nested" => nested = true,
                    "null" => null = true,
                    other => return Err(format!("unknown host {other:?}")),
                },
                "--seconds" => {
                    opts.seconds = value("--seconds")?
                        .parse()
                        .map_err(|e| format!("--seconds: {e}"))?
                }
                "--records" => opts.records = Some(PathBuf::from(value("--records")?)),
                "--dump" => opts.dump = Some(PathBuf::from(value("--dump")?)),
                "--snap" => opts.glide = GlidePolicy::Snap,
                "--items" => {
                    opts.items = value("--items")?
                        .parse()
                        .map_err(|e| format!("--items: {e}"))?
                }
                "--edges" => {
                    opts.edges = value("--edges")?
                        .parse()
                        .map_err(|e| format!("--edges: {e}"))?
                }
                "--one-output" => opts.second_output = false,
                "--shadows" => opts.shadows = true,
                "--pack-summaries" => opts.pack_summaries = true,
                "--hz" => {
                    opts.headless_hz =
                        Some(value("--hz")?.parse().map_err(|e| format!("--hz: {e}"))?)
                }
                "--text-mode" => {
                    opts.text_mode = match value("--text-mode")?.as_str() {
                        "auto" => TextMode::Auto,
                        "exact" => TextMode::Exact,
                        "ladder" => TextMode::Ladder,
                        "curve" => TextMode::Curve,
                        "none" => TextMode::None,
                        other => return Err(format!("unknown text mode {other:?}")),
                    }
                }
                "--body-lines" => {
                    opts.body_lines = value("--body-lines")?
                        .parse()
                        .map_err(|e| format!("--body-lines: {e}"))?
                }
                "--live-text" => opts.live_text = true,
                "--producer" => {
                    opts.producer = match value("--producer")?.as_str() {
                        "normal" => Some(false),
                        "slow" => Some(true),
                        other => return Err(format!("--producer: normal or slow, not {other}")),
                    }
                }
                "--zoom" => {
                    opts.zoom = Some(
                        value("--zoom")?
                            .parse()
                            .map_err(|e| format!("--zoom: {e}"))?,
                    )
                }
                "--label-px" => {
                    opts.label_px = Some(
                        value("--label-px")?
                            .parse()
                            .map_err(|e| format!("--label-px: {e}"))?,
                    )
                }
                "--fullscreen" => nested_opts.fullscreen = true,
                "--validation" => opts.validation = true,
                "--path-at" => {
                    opts.path_at = Some(
                        value("--path-at")?
                            .parse()
                            .map_err(|e| format!("--path-at: {e}"))?,
                    )
                }
                "--path-start" => {
                    opts.path_start = value("--path-start")?
                        .parse()
                        .map_err(|e| format!("--path-start: {e}"))?
                }
                "--small-scene" => opts.small_scene = true,
                "--h2-scale" => {
                    opts.h2_scale = value("--h2-scale")?
                        .parse()
                        .map_err(|e| format!("--h2-scale: {e}"))?
                }
                "--population" => {
                    opts.population = value("--population")?
                        .parse()
                        .map_err(|e| format!("--population: {e}"))?
                }
                "--no-grid" => opts.grid = false,
                "--unpaced" => opts.unpaced = true,
                "--program-size" => {
                    let v = value("--program-size")?;
                    opts.program_size = Some(if v == "full" {
                        (0, 0)
                    } else {
                        let (w, h) = v.split_once('x').ok_or("--program-size: WxH or full")?;
                        (
                            w.parse().map_err(|e| format!("--program-size: {e}"))?,
                            h.parse().map_err(|e| format!("--program-size: {e}"))?,
                        )
                    });
                }
                "--canvas" => opts.canvas = value("--canvas")?,
                "--static-windows" => {
                    opts.static_windows = value("--static-windows")?
                        .parse()
                        .map_err(|e| format!("--static-windows: {e}"))?
                }
                "--program-delay" => {
                    opts.program_delay_ms = value("--program-delay")?
                        .parse()
                        .map_err(|e| format!("--program-delay: {e}"))?
                }
                "--program-callback-commit" => opts.program_callback_commit = true,
                "--parent-noise" => {
                    nested_opts.parent_noise_hz = value("--parent-noise")?
                        .parse()
                        .map_err(|e| format!("--parent-noise: {e}"))?
                }
                "--lean" => lince_stage::gpu::freq::record_per_frame(false),
                "--producers" => {
                    opts.producers = value("--producers")?
                        .parse()
                        .map_err(|e| format!("--producers: {e}"))?
                }
                "--pointer" => {
                    opts.pointer = Some(
                        value("--pointer")?
                            .parse()
                            .map_err(|e| format!("--pointer: {e}"))?,
                    )
                }
                "--pictures" => {
                    let v = value("--pictures")?;
                    let (n, side) = v.split_once(':').ok_or("--pictures: N:SIDE")?;
                    opts.pictures = Some((
                        n.parse().map_err(|e| format!("--pictures: {e}"))?,
                        side.parse().map_err(|e| format!("--pictures: {e}"))?,
                    ));
                }
                other => return Err(format!("unknown option {other:?}")),
            }
            Ok(())
        })();
        if let Err(e) = parsed {
            eprintln!("stage-proof: {e}");
            return usage();
        }
    }
    if nested {
        opts.host = HostChoice::Nested(nested_opts);
    } else if null {
        opts.host = HostChoice::Null;
    }

    if scenario == "probe" {
        return match Gpu::new(DeviceConfig {
            wsi: nested,
            validation: opts.validation,
            world_msaa: None,
        }) {
            Ok(gpu) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(gpu.info()).unwrap_or_default()
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("stage-proof: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match scenarios::run(&scenario, &opts) {
        Ok(result) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&result).unwrap_or_default()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("stage-proof: {e}");
            ExitCode::FAILURE
        }
    }
}
