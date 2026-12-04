//! A source shown by the real Stage, on its null host: a GIF played by its media thread, its
//! stream attached to an image slot an item's chunk names, the Stage and the media thread on
//! one virtual clock. What the Stage latches at each moment is what the source's clock says
//! should be on screen, with one composed frame per frame of the GIF and nothing while the item
//! is off the output.

use lince_av::{Event, Media, Options, Player, State};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::media::StreamProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::time::test_clock::{self, VirtualClock};
use lince_wire::{ChunkPatch, ItemUpdate, PropPatch, Rect, ShellRequest, Txn};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PERIOD: u64 = 16_666_667;
const MS: u64 = 1_000_000;
const SLOT: u32 = slots::SURFACE;
const BOX: [f32; 2] = [200.0, 120.0];

/// A GIF of `frames` whole frames of 16 × 12, 100 ms each.
fn make_gif(dir: &Path, frames: u16) -> PathBuf {
    let path = dir.join("clip.gif");
    let palette: Vec<u8> = (0..16u8)
        .flat_map(|i| [i * 16, 255 - i * 16, 128])
        .collect();
    let file = std::fs::File::create(&path).expect("a file");
    let mut encoder = gif::Encoder::new(file, 16, 12, &palette).expect("a header");
    for k in 0..frames {
        let mut frame =
            gif::Frame::from_indexed_pixels(16, 12, vec![(k % 16) as u8; 16 * 12], None);
        frame.delay = 10;
        encoder.write_frame(&frame).expect("a frame");
    }
    path
}

struct Rig {
    stage: StageHandle,
    player: Player,
    clock: Arc<VirtualClock>,
    events: Arc<Mutex<Vec<Event>>>,
    /// Content's ends and its arena block, kept as long as the Stage runs.
    _ends: lince_wire::ContentEnds,
    _block: lince_wire::BlockGrant,
    dir: PathBuf,
}

impl Rig {
    fn probe(&mut self) -> Option<StreamProbe> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.stage.send(StageCtl::Surface(SurfaceCtl::StreamProbe {
            slot: SLOT,
            reply: tx,
        }));
        rx.recv_timeout(Duration::from_secs(30))
            .expect("the Stage answers")
    }

    fn held(&mut self) -> StreamProbe {
        self.probe().expect("the stream is attached")
    }

    /// The clock moves on by `ms`, a millisecond at a time: each step the Stage handles what is
    /// due, the media thread does what follows, and the Stage takes what it sent.
    fn pass(&mut self, ms: u64) {
        for _ in 0..ms {
            assert!(self.stage.step_clock(MS), "the Stage answers");
            assert!(
                self.player.settle(Duration::from_secs(30)),
                "the media thread settles"
            );
            self.held();
        }
    }

    fn frames(&self) -> u64 {
        self.stage.status.frames[0].load(Ordering::Relaxed)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(frames: u16) -> Rig {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("stage-null-{frames}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = make_gif(&dir, frames);
    let clock = VirtualClock::new();
    test_clock::install(Some(clock.clone()));
    let (stage_ends, mut ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        outputs: vec![HeadlessOutput {
            name: "A".into(),
            width: 800,
            height: 480,
            period_ns: PERIOD,
            scale: 1.0,
            phase_offset_ns: 0,
        }],
        stage: StageConfig::default(),
        fonts: None,
        clock: Some(clock.clone()),
    };
    let (stage, grants, item) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [0.0, 0.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [BOX[0] * 0.5, BOX[1] * 0.5, 0.0],
                premul_rgba8(30, 30, 40, 255),
                Authority::Authored,
            )
            .unwrap()
    })
    .unwrap();
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let sink = events.clone();
    let (player, source) = Player::open(
        Media::Gif(path),
        Options::default(),
        Box::new(move |e| sink.lock().expect("events").push(e)),
    )
    .expect("a media thread");
    let node = slots::INNER;
    let prims = [Prim::surface(
        Kind::Image,
        [0.0, 0.0, BOX[0], BOX[1]],
        SLOT,
        0xFFFF_FFFF,
        0,
        node,
        0,
    )];
    let mut block = grants.block;
    block.write(0, &prims).unwrap();
    let upd = ItemUpdate {
        item,
        chunks: vec![ChunkPatch::Insert {
            at: 0,
            range: ArenaRange {
                block: grants.block_index,
                first: 0,
                count: 1,
            },
            bounds: Rect::from_xywh(0.0, 0.0, BOX[0], BOX[1]),
            flags: chunk_flags::HAS_IMAGE,
            glyph_uses: None,
        }],
        props: vec![PropPatch::Add {
            slot: node,
            parent: NONE,
            xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            flags: 0,
            opacity: 1.0,
        }],
        size_serial: 1,
        ..Default::default()
    };
    ends.txn_tx.send(Box::new(Txn {
        items: vec![upd],
        shell: vec![ShellRequest::Stream { slot: SLOT, source }],
        turn: 1,
        ..Default::default()
    }));
    ends.txn_tx.flush();
    let mut rig = Rig {
        stage,
        player,
        clock,
        events,
        _ends: ends,
        _block: block,
        dir,
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    while rig.probe().is_none() {
        assert!(Instant::now() < deadline, "the stream is attached");
        std::thread::sleep(Duration::from_millis(1));
    }
    rig
}

#[test]
fn a_gif_is_shown_by_the_stage_frame_by_frame_at_its_times() {
    let mut rig = start(10);
    let mut t0 = None;
    for _ in 0..200 {
        rig.pass(1);
        if rig.held().latched == 1 {
            t0 = Some(rig.clock.now());
            break;
        }
    }
    let seen = t0.expect("the first frame is shown");
    assert_eq!(rig.held().last_pts, Some(0));
    assert_eq!(rig.player.state(), State::Playing);
    let begun = seen - rig.player.position() as u64;
    assert!(
        seen - begun <= 2 * PERIOD + 2 * MS,
        "shown {} ms after it began",
        (seen - begun) / MS
    );
    let composed = rig.frames();
    for k in 1..10u64 {
        let at = begun + k * 100 * MS;
        while rig.held().latched <= k {
            assert!(
                rig.clock.now() < at + 2 * PERIOD + 2 * MS,
                "frame {k} is late: {} ms past its time",
                (rig.clock.now() - at) / MS
            );
            rig.pass(1);
        }
        let now = rig.clock.now();
        assert!(
            now + PERIOD + 2 * MS >= at,
            "frame {k} was shown {} ms before its time",
            (at - now) / MS
        );
        assert_eq!(
            rig.held().last_pts,
            Some((k * 100 * MS) as i64),
            "frame {k}"
        );
        assert_eq!(
            rig.frames(),
            composed + k,
            "one composed frame for each frame of the GIF"
        );
    }
    rig.pass(250);
    assert_eq!(
        (rig.player.state(), rig.player.position()),
        (State::Ended, 1_000 * MS as i64)
    );
    assert_eq!(rig.frames(), composed + 9);
    let stats = rig.held();
    assert_eq!((stats.latched, stats.queued), (10, 0));
    assert!(
        rig.events
            .lock()
            .expect("events")
            .iter()
            .any(|e| matches!(e, Event::State(State::Ended)))
    );
}

#[test]
fn a_gif_off_the_output_is_not_decoded_and_catches_up_when_it_comes_back() {
    let mut rig = start(40);
    for _ in 0..200 {
        rig.pass(1);
        if rig.held().latched == 1 {
            break;
        }
    }
    assert_eq!(rig.held().latched, 1, "the first frame is shown");
    rig.stage.send(StageCtl::Camera {
        view: 0,
        centre: [5_000.0, 0.0],
        zoom: 1.0,
    });
    rig.pass(40);
    assert_eq!(rig.held().shown_on, 0);
    let (turns, latched, composed) = (rig.player.turns(), rig.held().latched, rig.frames());
    for _ in 0..10 {
        assert!(rig.stage.step_clock(100 * MS));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        (rig.player.turns(), rig.held().latched, rig.frames()),
        (turns, latched, composed)
    );
    let position = rig.player.position();
    assert!(
        position >= 1_000 * MS as i64,
        "the source ran on: {position}"
    );
    rig.stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom: 1.0,
    });
    let mut shown = None;
    for _ in 0..100 {
        rig.pass(1);
        let probe = rig.held();
        if let Some(pts) = probe.last_pts
            && pts >= position - 100 * MS as i64
        {
            shown = Some(pts);
            break;
        }
    }
    let pts = shown.expect("the frame of the position is shown");
    assert!(
        pts <= rig.player.position(),
        "never a frame ahead of the clock"
    );
    assert_eq!(rig.held().shown_on, 1);
}
