use super::*;
use lince_av::feed::{Access, RefRefused, Viewer, fixture};
use lince_wire::{Wake, media::{stream, Layout, MediaClock, PixelFormat}};
use nucleus::geist::stream::Receive;

fn activation() -> Activation {
    Activation { generation: 3, epoch: 9, calibration: 1, origin_ns: 120 }
}

fn spec() -> Spec {
    Spec { size: [32, 16], ..Spec::default() }
}

fn generate(pipe: &mut Pipeline, index: u32) -> ResultFrame {
    let time = pipe.interval(index).unwrap().end_ns;
    pipe.generate(index, || time).unwrap()
}

#[test]
fn processed_feed_preserves_five_ordered_pulses_under_preview_pressure() {
    for (hidden, processor) in [(false, Adapter::Reference), (true, Adapter::Percent)] {
        let settings = Spec { hidden, processor, ..spec() };
        let serialized = serde_json::to_vec(&settings).unwrap();
        let mut pipe = Pipeline::generated(serde_json::from_slice(&serialized).unwrap(), activation()).unwrap();
        let mut gate = PulseUtterance::new(activation().epoch).unwrap();
        let mut events = Vec::new();
        let mut held = None;
        for index in 0..600 {
            let result = generate(&mut pipe, index);
            let t = result.video.description().interval;
            assert_eq!(t.end_ns, 120 + (u64::from(index) + 1) * 1_000_000_000 / 60);
            assert_eq!(result.private_audio.description().interval, t);
            assert_eq!(result.caption, index.to_string());
            let video = result.video.bytes().unwrap();
            assert_eq!(&video[..4], &[255, 180, 0, 255]);
            assert_eq!(&video[8..12], &[29, 0, index as u8, 255]);
            assert_eq!(&video[124..128], &[index as u8, (index >> 8) as u8, 0, 255]);
            let high = matches!(index, 30 | 150 | 270 | 390 | 510);
            let input: i16 = if high { 32767 } else { 64 };
            assert!((result.score - f64::from(input) / 32767.).abs() < 1e-12);
            let audio = result.private_audio.bytes().unwrap();
            assert_eq!(audio.len(), 800 * 2 * 2);
            for frame in audio.chunks_exact(4) {
                assert_eq!(frame[..2], (input / 2).to_le_bytes());
                assert_eq!(frame[2..], (-input / 2).to_le_bytes());
            }
            if gate.accept(&result, t.end_ns, true) {
                events.push(index);
                assert!(!gate.accept(&result, t.end_ns, true));
            }
            if hidden {
                assert!(matches!(pipe.preview(), Err(Receive::Revoked)));
            } else if index == 0 {
                let preview = pipe.preview().unwrap();
                assert!(preview.shares_storage(&result.video));
                held = Some(preview);
            } else {
                assert!(matches!(pipe.preview(), Err(Receive::Empty)));
            }
        }
        let stats = pipe.stats();
        assert_eq!(events, [30, 150, 270, 390, 510]);
        assert_eq!((stats.pulses, stats.passes, stats.gaps), (5, 600, 0));
        assert_eq!(stats.preview.skipped, if hidden { 0 } else { 598 });
        assert_eq!(stats.audio.published, 600);
        drop(held);
        if !hidden { assert_eq!(pipe.preview().unwrap().description().sequence, 600); }
    }
}

#[test]
fn selected_picture_and_caption_share_one_stage_upload() {
    let mut pipe = Pipeline::generated(spec(), activation()).unwrap();
    let (mut writer, mut source) = stream(Arc::new(MediaClock::new()), Wake::parked());
    let layout = Layout::new(32, 16, PixelFormat::Rgba8).unwrap();
    writer.configure(layout);
    assert_eq!(source.poll(&mut |_| {}), Some(layout));
    source.set_shown(true, None);
    assert!(!writer.publish_indexed(1, 0, &[0; 8]));
    for index in 0..2 {
        let sample = generate(&mut pipe, index);
        let preview = pipe.preview().unwrap();
        assert!(preview.shares_storage(&sample.video));
        source.grant(Box::new(vec![0u8; layout.bytes()]));
        assert!(writer.publish_indexed_with(
            preview.description().sequence, 0, preview.bytes().unwrap(),
            |upload| worker::caption(upload, spec().size, &sample.caption),
        ));
    }
    assert!(writer.latched_sequence().is_none());
    source.poll(&mut |_| {});
    let mut latched = source.latch(0, &mut |_| {}).unwrap();
    assert_eq!(writer.latched_sequence(), Some(2));
    assert_eq!(writer.stats().late, 1);
    let out = latched.mem.bytes_mut();
    assert_eq!(&out[8..12], &[29, 0, 1, 255]);
    assert_eq!(&out[..4], &[255, 180, 0, 255]);
    let offset = (10 * 32 + 1) * 4;
    assert_eq!(out[offset..offset + 8], [0,0,0,255,255,255,255,255]);
    assert!(source.give_back(latched.mem).is_ok());
    writer.seek();
    assert!(writer.latched_sequence().is_none());
}

#[test]
fn generated_inputs_and_adapter_are_independently_observable() {
    for (instruction, patch, x, colour) in [
        (Instruction::Mirror, Patch::Amber, 29, [255,180,0,255]),
        (Instruction::Copy, Patch::Amber, 2, [255,180,0,255]),
        (Instruction::Mirror, Patch::Blue, 29, [0,40,255,255]),
    ] {
        let mut pipe = Pipeline::generated(Spec { instruction, patch, ..spec() }, activation()).unwrap();
        let sample = generate(&mut pipe, 5);
        let bytes = sample.video.bytes().unwrap();
        assert_eq!(&bytes[8..12], &[x, 0, 5, 255]);
        assert_eq!(bytes[..4], colour);
    }
    let mut mismatch = Pipeline::open(spec(), activation(), Patch::Amber.photo(), Box::new(Percent)).unwrap();
    let end = mismatch.interval(0).unwrap().end_ns;
    assert!(mismatch.generate(0, || end).is_err());
    assert!(matches!(mismatch.preview(), Err(Receive::Empty)));
    assert_eq!(mismatch.stats().gaps, 1);
    let large = Spec { size: [1920,1080], ..spec() };
    assert_eq!(large.reserved_rgba_bytes().unwrap(), 49_766_400);
    assert!(Spec { size: [u32::MAX, 100], ..spec() }.validate().is_err());
    assert!(serde_json::from_value::<Spec>(json!({"camera":1})).is_err());
}

#[test]
fn gaps_deadlines_and_retired_sessions_never_create_a_rising_edge() {
    let mut pipe = Pipeline::generated(spec(), activation()).unwrap();
    let low = generate(&mut pipe, 28);
    assert!(!low.rising);
    drop(low);
    let time = pipe.interval(29).unwrap();
    let missing = Block {
        activation: activation(), index: 29, video: time, audio: time, samples: 23200..23999,
    };
    assert!(pipe.submit(missing, |_| panic!(), |_| panic!(), || time.end_ns).is_err());
    assert!(!generate(&mut pipe, 30).rising);
    assert!(pipe.generate(30, || time.end_ns).is_err());
    let calls = Cell::new(0);
    let end = pipe.interval(31).unwrap().end_ns;
    assert!(pipe.generate(31, || {
        calls.set(calls.get() + 1);
        if calls.get() >= 3 { end + 50_000_000 } else { end }
    }).is_err());
    let frame = generate(&mut pipe, 32);
    let preview = pipe.preview().unwrap();
    assert!(preview.shares_storage(&frame.video));
    pipe.preview_enabled(false).unwrap();
    assert!(preview.bytes().is_none());
    assert!(frame.video.bytes().is_some());
    pipe.revoke();
    assert!(frame.video.bytes().is_none());
    assert!(frame.private_audio.bytes().is_none());
    assert!(pipe.generate(33, || u64::MAX).is_err());
}

#[test]
fn transport_requires_a_fresh_exact_reference_and_destination() {
    let mut one = Pipeline::generated(spec(), activation()).unwrap();
    let mut two = Pipeline::generated(spec(), activation()).unwrap();
    let a = generate(&mut one, 0);
    let b = generate(&mut two, 0);
    let deadline = a.expires_ns;
    let lease = &a.video;
    let at = a.completed_ns;
    let grant = || Disclosure::issue(lease, "worker".into(), deadline, 2048, |_, _| true).unwrap();
    assert!(Disclosure::issue(lease, "worker".into(), deadline, 2048, |_, _| false).is_err());
    assert!(Disclosure::issue(lease, "worker".into(), deadline, 2047, |_, _| true).is_err());
    assert!(grant().send("other", lease.description(), at, |_| panic!()).is_err());
    assert!(grant().send("worker", b.video.description(), at, |_| panic!()).is_err());
    assert!(grant().send("worker", lease.description(), deadline, |_| panic!()).is_err());
    assert_eq!(grant().send("worker", lease.description(), at, |_| Ok(())).unwrap(), 2048);
    one.revoke();
    assert!(grant().send("worker", lease.description(), at, |_| panic!()).is_err());
}

#[test]
fn feed_metadata_is_immutable_and_downgrading_the_last_viewer_closes_capture() {
    let (mut feeds, _, control) = fixture::feeds().unwrap();
    let viewer = Viewer(101);
    let source = fixture::TABLE;
    assert!(matches!(feeds.frame_ref(source, viewer, 0, 10), Err(RefRefused::Denied)));
    feeds.grant(source, viewer, Access::Pixels).unwrap();
    feeds.pump(0);
    let live=feeds.pixel_grant(source,viewer).unwrap();
    assert!(live.current());
    let ticket = feeds.frame_ref(source, viewer, 1, 10).unwrap();
    let (mut other, _, _) = fixture::feeds().unwrap();
    other.grant(source, viewer, Access::Pixels).unwrap();
    other.pump(0);
    let same_number = other.frame_ref(source, viewer, 1, 10).unwrap();
    assert_eq!(same_number.token, ticket.token);
    assert!(matches!(feeds.resolve(&same_number, 1), Err(RefRefused::Unknown)));
    feeds.release_ref(&same_number);
    assert_eq!(feeds.refs_held(source), 1);
    let mut stale = ticket.clone();
    stale.meta.sequence += 1;
    assert!(matches!(feeds.peek(&stale, 1), Err(RefRefused::Stale)));
    stale = ticket.clone();
    stale.expires_ns += 1;
    assert!(matches!(feeds.peek(&stale, 1), Err(RefRefused::Stale)));
    let mut rgba = vec![0u8; 640 * 480 * 4];
    let lease = feeds.peek(&ticket, 1).unwrap();
    assert_eq!(lease.write_luma_rgba(&mut rgba).unwrap(), 0);
    assert!(rgba.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255));
    feeds.grant(source, viewer, Access::Metadata).unwrap();
    assert!(matches!(feeds.peek(&ticket, 1), Err(RefRefused::Revoked)));
    assert_eq!(feeds.refs_held(source), 0);
    assert!(!control.is_open());
    assert!(!live.current());
    feeds.grant(source,viewer,Access::Pixels).unwrap();
    let latest=feeds.pixel_grant(source,viewer).unwrap();
    assert!(latest.current() && !live.current());
    feeds.revoke(source,viewer).unwrap();
    assert!(!latest.current());
}

#[test]
fn only_pending_acquisition_can_align_its_first_window() {
    let mut pipe=Pipeline::generated(spec(),activation()).unwrap();
    let ready=activation().origin_ns+2_000_000_000;
    pipe.start_clock(ready).unwrap();
    let first=generate(&mut pipe,0);
    assert_eq!(first.video.description().interval.start_ns,ready);
    assert!(pipe.start_clock(ready+10_000_000).is_err());
    drop(first);
    pipe.revoke();
    assert!(pipe.start_clock(ready+20_000_000).is_err());
}

#[test]
fn a_named_source_needs_its_own_square_and_a_new_grant_on_reopen() {
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::vocab::Lod;
    let (content, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage = StageDouble::new(content, block, [1024., 768.]);
    super::super::install(stage.w());
    register_square(stage.w(), 11);
    stage.w().add_item(11, "Square", Rc::new(layer));
    stage.place(11, [0., 0.], [320., 180.], Lod::Live);
    stage.attach();
    let w = stage.w();
    let subject = super::super::subject(w, 11).unwrap();
    let mut settings = spec();
    settings.source = Some("feed".into());
    let call = Call {
        owner: "desktop".into(), version: 1, member: "media/start".into(),
        subject: subject.clone(), part: vec![], args: json!(settings),
    };
    let source = Call {
        owner: "desktop".into(), version: 1, member: "event".into(),
        subject, part: vec!["media".into()], args: Value::Null,
    };
    let id = event(w, &source).unwrap();
    assert_eq!(id["events"], json!(["pulse"]));
    assert!(invoke(w, &call, None).is_err());
    let grant = |capture| Grant::new(
        settings.clone(), u64::MAX, 1, false, capture, |_, _| panic!("Checking must not open a feed"),
    ).unwrap();
    assert!(authorize(w, 11, grant(vec![11])).is_err());
    authorize(w, 11, grant(vec![])).unwrap();
    let guard = invoke(w, &call, None).unwrap();
    assert_eq!(guard["guard"]["incarnation"], id["incarnation"]);
    let mut changed = call.clone();
    changed.args["frames"] = json!(599);
    assert!(invoke(w, &changed, None).is_err());
    w.release_item(11);
    w.build_item(11);
    assert_eq!(event(w, &source).unwrap(), id);
    withdraw(w, 11);
    assert!(invoke(w, &call, None).is_err());
    forget(w, 11);
    assert!(event(w, &source).is_err());
    register_square(w, 11);
    assert_ne!(event(w, &source).unwrap(), id);
    assert!(invoke(w, &call, None).is_err());
}

#[test]
fn live_feed_uses_the_current_shared_surface_and_disjoint_audio_grant() {
    use lince_av::feed::{
        Feeds, Known, Transport,
        decode::{Pool as DecoderPool, SurfaceDouble},
        ingress::SyntheticRoom,
    };
    use nucleus::geist::stream::{Capacity, ClockMap, Format, Overflow, Pool, Sample};
    let mut feeds = Feeds::new(DecoderPool::new(4, fixture::VGA).unwrap(), vec![Box::new(SurfaceDouble::default())]);
    let (room, owner) = SyntheticRoom::new(fixture::VGA, 60);
    let mut descriptor = fixture::table();
    descriptor.clock.uncertainty_ns = Known::Calibrated(0);
    feeds.attach(descriptor, Transport { endpoint: "in-process".into(), credential: None }, Box::new(room)).unwrap();
    let viewer = Viewer(712);
    feeds.grant(fixture::TABLE, viewer, Access::Pixels).unwrap();
    let settings = Spec { source: Some("fixture".into()), size: fixture::VGA, ..spec() };
    let pipe = Pipeline::open(settings, activation(), Patch::Blue.photo(), Box::new(Reference)).unwrap();
    let end = pipe.interval(0).unwrap();
    assert_eq!(feeds.pump(end.end_ns).decoded, 1);
    let mut route = FeedRoute::new(&feeds, fixture::TABLE, viewer, ClockMap {
        source_epoch: 1, destination_epoch: 9, source_origin_ns: 0, destination_origin_ns: 0,
        numerator: 1, denominator: 1, error_ns: 0,
    }, pipe).unwrap();
    let mut sound = Pool::new("other".into(), Format::Audio {
        rate: 48_000, channels: 2, frames: 800, sample: Sample::I16Le,
    }, activation().generation, 1, 2, 6400).unwrap();
    sound.attach("processor".into(), Capacity { items: 1, bytes: 3200, overflow: Overflow::Gap }).unwrap();
    sound.publish(end, |pcm| { pcm.fill(0); Ok(()) }).unwrap();
    let audio = sound.take("processor").unwrap();
    let result = route.capture(&mut feeds, 0, &audio, || end.end_ns).unwrap();
    assert_eq!(result.score, 0.);
    assert_eq!(result.video.bytes().unwrap()[..4], [0, 40, 255, 255]);
    assert_eq!(feeds.refs_held(fixture::TABLE), 0);
    assert!(owner.is_open());
    feeds.revoke(fixture::TABLE, viewer).unwrap();
    assert!(route.capture(&mut feeds, 1, &audio, || end.end_ns + 1).is_err());
    assert!(result.video.bytes().is_none());
    assert!(audio.bytes().is_some());
    assert!(!owner.is_open());
}

#[test]
fn a_decision_follows_the_audio_window_when_camera_exposure_was_earlier() {
    let mut pipe = Pipeline::generated(spec(), activation()).unwrap();
    drop(generate(&mut pipe, 29));
    let audio = pipe.interval(30).unwrap();
    let mut video = audio;
    video.end_ns -= 1_000_000;
    video.start_ns = video.end_ns;
    let frame = pipe.submit(
        Block { activation: activation(), index: 30, video, audio, samples: 24000..24800 },
        |out| { processor::pattern(30, 32, out); Ok(0) },
        |out| { processor::pulse(30, out); Ok(()) },
        || audio.end_ns,
    ).unwrap();
    let mut gate = PulseUtterance::new(activation().epoch).unwrap();
    let payload = gate.event(&frame, audio.end_ns, true).unwrap();
    assert_eq!(payload["end_ns"], audio.end_ns.to_string());
    assert_eq!(payload["sequence"], frame.decision.sequence.to_string());
}

#[test]
fn a_partial_or_duplicate_recognition_cannot_trigger_the_impulse() {
    use lince_laboratory::geist::control::scene::motion::Utterance;
    let mut gate = PulseUtterance::new(9).unwrap();
    let utterance = |id, score, is_final| Utterance {
        source_epoch: 9, id, score, is_final, ended_ns: 100,
    };
    assert!(!gate.transcript(utterance(1, 0.89, true), 101, true));
    assert!(!gate.transcript(utterance(2, 0.90, false), 101, true));
    assert!(gate.transcript(utterance(2, 0.90, true), 500_000_100, true));
    assert!(!gate.transcript(utterance(2, 0.90, true), 500_000_100, true));
    assert!(!gate.transcript(utterance(3, 1.0, true), 500_000_101, true));
    assert!(!gate.transcript(utterance(4, 1.0, true), 500_000_102, false));
}

#[test]
fn private_recording_uses_the_normal_processor_without_devices_or_paths() {
    use std::io::Cursor;
    let mut bytes=Cursor::new(Vec::new());
    let mut file=hound::WavWriter::new(&mut bytes,hound::WavSpec {
        channels:1,sample_rate:AUDIO_RATE,bits_per_sample:16,sample_format:hound::SampleFormat::Int,
    }).unwrap();
    for level in [0i16,32000] {
        for _ in 0..WINDOW {file.write_sample(level).unwrap();}
    }
    file.finalize().unwrap();
    let wave=bytes.into_inner();
    let settings=Spec {frames:2,source:Some("file".into()),hidden:true,..spec()};
    let long=Spec {frames:3,..settings.clone()};
    assert!(Recording::new(&long,None,Some(wave.clone())).is_err());
    let recording=Recording::new(&settings,None,Some(wave)).unwrap();
    let pipeline=Pipeline::open(settings.clone(),activation(),settings.patch.photo(),
        processor::built_in(&settings)).unwrap();
    let mut playback=recording.attach(pipeline).unwrap();
    for index in 0..2 {
        let end=playback.pipeline().interval(index).unwrap().end_ns;
        let frame=playback.window(index,||end).unwrap();
        assert_eq!(frame.rising,index==1);
        let level=if index==0 {0i16}else{16000};
        assert!(frame.private_audio.bytes().unwrap().chunks_exact(2)
            .all(|v|v==level.to_le_bytes()));
        assert!(playback.window(index,||end).is_err());
    }
}


#[test]
fn output_withdrawal_silences_queued_windows_without_stopping_video() {
    use lince_av::audio::{Audio,device::Null};
    let (null,pump)=Null::manual(AUDIO_RATE);
    let audio=Audio::start(Box::new(null),Box::new(|_|{})).unwrap();
    let voice=audio.monitor_voice(Arc::new(MediaClock::new()),Wake::parked()).unwrap();
    assert!(audio.settle(std::time::Duration::from_secs(5)));
    assert_eq!(voice.output_ready(),Ok(true));
    let stop=voice.restrict_output(u64::MAX).unwrap();
    let mut sink=playback::Playback::new(Some(voice),activation().epoch);
    let mut pipeline=Pipeline::generated(spec(),activation()).unwrap();
    for i in 0..2 {
        let result=generate(&mut pipeline,i);
        sink.submit_at(&result,false,result.completed_ns);
    }
    assert_eq!(sink.counts().unwrap().submitted_frames,2*WINDOW);
    assert!(pump.render(1).iter().any(|v|*v!=0.));
    stop.stop();
    assert!(pump.render(8).iter().all(|v|*v==0.));
    let third=generate(&mut pipeline,2);
    sink.submit_at(&third,false,third.completed_ns);
    assert!(sink.counts().unwrap().interrupted);
    assert_eq!(pipeline.stats().passes,3);
    assert_eq!(third.caption,"2");
}
