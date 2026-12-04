//! A GIF played through its media thread.

use super::*;
use crate::Error;
use crate::exchange::MEMORIES;
use crate::gif::Gif;
use crate::gif::testing::{TestFrame, gif_bytes};
use std::io::Cursor;

/// Ten frames of 100 ms on an 8 × 6 picture: a whole first frame, then 2 × 2 squares. Returns
/// the file and the picture after each frame.
fn clip(scratch: &Scratch) -> (PathBuf, Vec<Vec<u8>>) {
    let mut frames = vec![TestFrame::solid([0, 0, 8, 6], 1, 10)];
    for k in 1..10u16 {
        frames.push(TestFrame::solid(
            [(k % 4) * 2, (k / 4) * 2, 2, 2],
            (k % 6 + 2) as u8,
            10,
        ));
    }
    let bytes = gif_bytes([8, 6], &frames);
    let mut gif = Gif::open(Cursor::new(bytes.clone())).expect("the clip");
    let mut pictures = Vec::new();
    while gif.advance().expect("decodes").is_some() {
        pictures.push(gif.canvas().to_vec());
    }
    assert_eq!(pictures.len(), 10);
    (scratch.write("clip.gif", &bytes), pictures)
}

/// The clip opened and shown, its memory granted and filled: the next presented frame shows
/// frame 0.
fn playing(scratch: &Scratch, options: Options) -> (Rig, Vec<Vec<u8>>) {
    let (path, pictures) = clip(scratch);
    let mut rig = Rig::open(Media::Gif(path), options);
    rig.screen.show(true, None);
    rig.ready();
    assert_eq!(
        rig.frame(),
        None,
        "the layout is seen and memory granted; nothing is due yet"
    );
    (rig, pictures)
}

#[test]
fn a_gif_shows_each_frame_at_its_time_and_ends() {
    let scratch = Scratch::new("gif-plays");
    let (path, pictures) = clip(&scratch);
    let mut rig = Rig::open(Media::Gif(path), Options::default());
    rig.screen.show(true, None);
    let info = rig.ready();
    assert_eq!(
        info,
        Info {
            size: [8, 6],
            duration: Some(1000 * MS),
            frames: Some(10),
            rate: None,
            sound: false
        }
    );
    assert_eq!(rig.frame(), None);
    assert_eq!(rig.stats().published, MEMORIES as u64);
    assert_eq!(
        rig.player.position(),
        0,
        "it runs from the moment its first frame is out"
    );
    for k in 0..10i64 {
        if k == 0 {
            assert_eq!(rig.frame(), Some(0));
        } else {
            assert_eq!(rig.step(98), None, "frame {k} is not shown before its time");
            assert_eq!(rig.step(2), Some(k * 100 * MS));
        }
        assert_eq!(
            rig.screen.picture(),
            &pictures[k as usize][..],
            "the picture after frame {k}"
        );
        assert_eq!(rig.player.position(), k * 100 * MS);
    }
    assert_eq!(
        rig.stats(),
        Stats {
            published: 10,
            latched: 10,
            late: 0,
            stale: 0
        }
    );
    assert_eq!(rig.screen.copied, (8 * 6 + 9 * 4) * 4);
    assert_eq!(rig.step(99), None);
    assert_eq!(rig.player.state(), State::Playing);
    assert_eq!(rig.step(1), None);
    assert_eq!(
        (rig.player.state(), rig.player.position()),
        (State::Ended, 1000 * MS)
    );
    rig.step(5_000);
    assert_eq!(rig.player.position(), 1000 * MS, "it stands at its end");
    assert_eq!(
        rig.events(),
        vec![
            Event::Ready(info),
            Event::State(State::Playing),
            Event::State(State::Ended)
        ]
    );
}

#[test]
fn nothing_is_decoded_while_nothing_shows_the_stream() {
    let scratch = Scratch::new("gif-hidden");
    let (path, pictures) = clip(&scratch);
    let mut rig = Rig::open(Media::Gif(path), Options::default());
    rig.ready();
    assert_eq!(rig.frame(), None);
    rig.clock.advance(5_000 * MS as u64);
    rig.settle();
    assert_eq!(
        (
            rig.stats().published,
            rig.screen.grants,
            rig.player.position(),
            rig.player.state()
        ),
        (0, 0, 0, State::Playing)
    );
    rig.screen.show(true, None);
    assert_eq!(rig.frame(), None);
    assert_eq!(rig.frame(), Some(0));
    assert_eq!(rig.stats().published, 3);
    rig.screen.show(false, None);
    rig.settle();
    let turns = rig.player.turns();
    rig.clock.advance(650 * MS as u64);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        rig.player.turns(),
        turns,
        "a hidden source's thread does not run"
    );
    assert_eq!(
        (rig.stats().published, rig.player.position()),
        (3, 650 * MS)
    );
    rig.screen.show(true, None);
    rig.settle();
    assert_eq!(
        rig.next(),
        Some(600 * MS),
        "the queued frames are over: the next one shown is frame 6"
    );
    assert_eq!(rig.screen.picture(), &pictures[6][..]);
    assert_eq!(
        rig.screen.shown.last().map(|f| f.damage),
        Some([0, 0, 8, 6]),
        "whole after the gap"
    );
    assert_eq!(
        rig.stats(),
        Stats {
            published: 6,
            latched: 2,
            late: 0,
            stale: 2
        }
    );
    assert_eq!(rig.step(48), None);
    assert_eq!(rig.step(2), Some(700 * MS));
    assert_eq!(rig.screen.picture(), &pictures[7][..]);
}

#[test]
fn a_pause_holds_the_picture_and_playing_goes_on_from_there() {
    let scratch = Scratch::new("gif-pause");
    let (mut rig, pictures) = playing(&scratch, Options::default());
    assert_eq!(rig.frame(), Some(0));
    assert_eq!(rig.step(100), Some(100 * MS));
    rig.clock.advance(50 * MS as u64);
    rig.player.pause();
    rig.settle();
    assert_eq!(
        (rig.player.state(), rig.player.position()),
        (State::Paused, 150 * MS)
    );
    for _ in 0..5 {
        assert_eq!(rig.step(1_000), None);
    }
    assert_eq!(rig.player.position(), 150 * MS);
    assert_eq!(rig.screen.picture(), &pictures[1][..]);
    assert_eq!(rig.screen.next_due(), None, "a paused source arms no wake");
    let turns = rig.player.turns();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        rig.player.turns(),
        turns,
        "a paused source's thread does not run"
    );
    rig.player.play();
    rig.settle();
    assert_eq!(rig.player.state(), State::Playing);
    assert_eq!(
        rig.screen.next_due(),
        Some(rig.now() + 50 * MS as u64),
        "and the consumer is told when the next frame is due"
    );
    assert_eq!(rig.step(48), None);
    assert_eq!(rig.step(2), Some(200 * MS));
    assert_eq!(
        rig.events()[1..],
        [
            Event::State(State::Playing),
            Event::State(State::Paused),
            Event::State(State::Playing)
        ]
    );
}

#[test]
fn a_source_opened_paused_shows_the_frame_of_its_position_and_no_other() {
    let scratch = Scratch::new("gif-still");
    let (mut rig, pictures) = playing(
        &scratch,
        Options {
            position: 450 * MS,
            paused: true,
            ..Options::default()
        },
    );
    assert_eq!(rig.frame(), Some(400 * MS));
    assert_eq!(rig.screen.picture(), &pictures[4][..]);
    assert_eq!(
        (
            rig.stats().published,
            rig.player.state(),
            rig.player.position()
        ),
        (1, State::Paused, 450 * MS)
    );
    assert_eq!(rig.step(10_000), None);
    rig.player.seek(120 * MS);
    rig.settle();
    assert_eq!(rig.frame(), Some(100 * MS));
    assert_eq!(rig.screen.picture(), &pictures[1][..]);
    rig.player.seek(999 * MS);
    rig.settle();
    assert_eq!(rig.frame(), Some(900 * MS));
    assert_eq!(rig.screen.picture(), &pictures[9][..]);
    assert_eq!(
        (
            rig.stats().published,
            rig.player.position(),
            rig.player.state()
        ),
        (3, 999 * MS, State::Paused)
    );
    rig.player.play();
    rig.settle();
    assert_eq!(rig.step(1), None);
    assert_eq!(
        (rig.player.state(), rig.player.position()),
        (State::Ended, 1000 * MS)
    );
}

#[test]
fn a_seek_while_playing_restarts_from_the_new_position() {
    let scratch = Scratch::new("gif-seek");
    let (mut rig, pictures) = playing(&scratch, Options::default());
    assert_eq!(rig.frame(), Some(0));
    assert_eq!(rig.step(100), Some(100 * MS));
    assert_eq!(rig.step(100), Some(200 * MS));
    rig.player.seek(730 * MS);
    rig.settle();
    assert_eq!(rig.player.position(), 730 * MS);
    assert_eq!(
        rig.next(),
        Some(700 * MS),
        "the queued frames went back: the next one shown is frame 7"
    );
    assert_eq!(rig.stats().stale, 2);
    assert_eq!(rig.screen.picture(), &pictures[7][..]);
    assert_eq!(rig.step(68), None);
    assert_eq!(rig.step(2), Some(800 * MS));
    rig.player.seek(50 * MS);
    rig.settle();
    assert_eq!(rig.next(), Some(0));
    assert_eq!(rig.screen.picture(), &pictures[0][..]);
    assert_eq!(rig.step(50), Some(100 * MS));
    assert_eq!(rig.screen.picture(), &pictures[1][..]);
    rig.player.seek(i64::MAX);
    rig.settle();
    assert_eq!(rig.player.position(), 1000 * MS);
    assert_eq!(rig.next(), Some(900 * MS));
    assert_eq!(
        rig.screen.picture(),
        &pictures[9][..],
        "the last frame is the picture of the end"
    );
    rig.settle();
    assert_eq!(rig.player.state(), State::Ended);
    rig.player.seek(-5);
    rig.settle();
    assert_eq!(
        (rig.player.position(), rig.player.state()),
        (0, State::Playing),
        "a seek after the end plays again"
    );
    assert_eq!(rig.next(), Some(0));
}

#[test]
fn a_stream_at_rest_keeps_nothing_and_comes_back_with_the_picture_of_its_position() {
    let scratch = Scratch::new("gif-rest");
    let (mut rig, pictures) = playing(&scratch, Options::default());
    assert_eq!(rig.frame(), Some(0));
    assert_eq!(rig.screen.grants, MEMORIES);
    rig.screen.show(false, None);
    rig.clock.advance(300 * MS as u64);
    rig.screen.rest();
    rig.settle();
    rig.screen.frame(rig.now());
    assert_eq!(
        rig.screen.released, MEMORIES,
        "nothing is kept for a stream at rest"
    );
    let turns = rig.player.turns();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rig.player.turns(), turns);
    rig.clock.advance(5_000 * MS as u64);
    rig.settle();
    assert_eq!(
        (rig.player.state(), rig.player.position()),
        (State::Ended, 1000 * MS)
    );
    rig.screen.show(true, None);
    assert_eq!(rig.frame(), None);
    assert_eq!(rig.screen.grants, 2 * MEMORIES);
    assert_eq!(rig.frame(), Some(900 * MS));
    assert_eq!(rig.screen.picture(), &pictures[9][..]);
    assert_eq!(
        rig.screen.shown.last().map(|f| f.damage),
        Some([0, 0, 8, 6])
    );
    rig.player.seek(0);
    rig.settle();
    assert_eq!(rig.next(), Some(0));
    assert_eq!(rig.step(100), Some(100 * MS));
}

#[test]
fn a_file_that_cannot_be_played_fails_in_a_state_a_tool_can_show() {
    let scratch = Scratch::new("gif-fails");
    let mut rig = Rig::open(Media::Gif(scratch.path("missing.gif")), Options::default());
    assert!(matches!(rig.failed(), Error::Open(_)));
    rig.settle();
    assert_eq!(rig.events().len(), 1, "one event: the failure");
    let mut rig = Rig::open(
        Media::Gif(scratch.write("text.gif", b"plain text, no picture")),
        Options::default(),
    );
    let error = rig.failed();
    assert_eq!(
        (error.clone(), error.to_string()),
        (Error::NotGif, "Choose a GIF video file".to_owned())
    );
    let wide = gif_bytes([1921, 4], &[TestFrame::solid([0, 0, 1, 1], 1, 10)]);
    let mut rig = Rig::open(
        Media::Gif(scratch.write("wide.gif", &wide)),
        Options::default(),
    );
    assert_eq!(
        rig.failed().to_string(),
        "Video dimensions exceed 1920 × 1080"
    );
    rig.player.play();
    rig.player.seek(5);
    rig.settle();
    assert_eq!(rig.player.state(), State::Failed);
    let Rig { player, .. } = rig;
    player.join();
}

#[test]
fn a_file_cut_short_plays_up_to_the_damage_and_then_fails() {
    let scratch = Scratch::new("gif-cut");
    let frames: Vec<TestFrame> = (0..6u8)
        .map(|i| TestFrame::solid([0, 0, 32, 32], i % 7 + 1, 10))
        .collect();
    let whole = gif_bytes([32, 32], &frames);
    let mut bytes = whole.clone();
    let cut = bytes.len() - 6;
    bytes.truncate(cut);
    let path = scratch.write("cut.gif", &bytes);
    let mut rig = Rig::open(Media::Gif(path), Options::default());
    rig.screen.show(true, None);
    rig.until("the file to open or fail", |rig| {
        rig.events()
            .iter()
            .any(|e| matches!(e, Event::Ready(_) | Event::Failed(_)))
    });
    for _ in 0..12 {
        rig.step(100);
    }
    let ended = rig.player.state();
    assert!(matches!(ended, State::Failed | State::Ended), "{ended:?}");
}

#[test]
fn closing_ends_the_thread_and_tells_the_stream() {
    let scratch = Scratch::new("gif-close");
    let (mut rig, _) = playing(&scratch, Options::default());
    assert_eq!(rig.frame(), Some(0));
    let Rig {
        player,
        mut screen,
        clock,
        events,
    } = rig;
    player.join();
    assert!(screen.source.producer_gone());
    assert_eq!(
        events.lock().expect("the events").last(),
        Some(&Event::State(State::Closed))
    );
    clock.advance(100 * MS as u64);
    assert_eq!(screen.frame(clock.now()), Some(100 * MS));
}

#[test]
fn dropping_the_handle_closes_the_source_without_waiting() {
    let scratch = Scratch::new("gif-drop");
    let (rig, _) = playing(&scratch, Options::default());
    let Rig { player, screen, .. } = rig;
    drop(player);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !screen.source.producer_gone() {
        assert!(Instant::now() < deadline, "the thread ends by itself");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_screen_going_away_stops_the_decoding() {
    let scratch = Scratch::new("gif-gone");
    let (mut rig, _) = playing(&scratch, Options::default());
    assert_eq!(rig.frame(), Some(0));
    let Rig {
        mut player,
        screen,
        clock,
        ..
    } = rig;
    drop(screen);
    assert!(player.settle(Duration::from_secs(30)));
    let turns = player.turns();
    clock.advance(400 * MS as u64);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        player.turns(),
        turns,
        "nobody holds the stream: its thread sleeps"
    );
    assert_eq!(player.position(), 400 * MS, "the source runs on");
    player.join();
}
