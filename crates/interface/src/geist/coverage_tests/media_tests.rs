//! Mount a real Square in the private Content harness. The pipeline checks
//! use generated samples and a memory-only recording on a controlled clock.
use super::*;
use crate::geist::media::{
    self, Activation, Adapter, Inputs, Instruction, Patch, Pipeline, Processor, PulseUtterance,
    Recording, Reference, Reply, Session, Spec,
};
use lince_content::vocab::Lod;
use std::rc::Rc;

fn observe(cases:&mut Cases,family:&str,member:&str,value:&Value,refusal:&str) {
    cases.save(family,member,json!({"kind":"private Square","refusal":refusal,
        "digest":nucleus::json::sha256_hex(value).unwrap()}));
}

fn activation()->Activation {
    Activation{generation:3,epoch:9,calibration:1,origin_ns:120}
}

struct Instructions;
impl Processor for Instructions {
    fn process(&mut self,input:Inputs<'_>,video:&mut [u8],audio:&mut [u8])->Result<Reply,String> {
        if input.instruction!="preserve the image" {return Err("Unexpected instruction".into());}
        Reference.process(Inputs{instruction:"copy",..input},video,audio)
    }
}

pub(super) fn instructions(cases:&mut Cases) {
    let spec=Spec{size:[32,16],frames:1,source:Some("private-recording".into()),hidden:true,
        instruction:Instruction::Text("preserve the image".into()),..Spec::default()};
    let mut buffer=std::io::Cursor::new(Vec::new());
    let mut wav=hound::WavWriter::new(&mut buffer,hound::WavSpec{
        channels:1,sample_rate:media::AUDIO_RATE,bits_per_sample:16,sample_format:hound::SampleFormat::Int,
    }).unwrap();
    for _ in 0..media::WINDOW {wav.write_sample(16000i16).unwrap();}
    wav.finalize().unwrap();
    let run=|settings:Spec| {
        let recording=Recording::new(&settings,None,Some(buffer.get_ref().clone())).unwrap();
        let pipeline=Pipeline::open(settings.clone(),activation(),settings.patch.photo(),Box::new(Instructions)).unwrap();
        let mut stream=recording.attach(pipeline).unwrap();
        let end=stream.pipeline().interval(0).unwrap().end_ns;
        stream.window(0,||end).map(|frame|{
            assert_eq!(frame.caption,"0");
            assert!(frame.private_audio.bytes().unwrap().chunks_exact(2).all(|s|s==8000i16.to_le_bytes()));
            json!([frame.score,frame.caption])
        })
    };
    let frame=run(spec.clone()).unwrap();
    assert!(run(Spec{instruction:Instruction::Text("unrecognized".into()),..spec}).is_err());
    observe(cases,"media-instructions","text",&frame,"processor rejected unknown text");
}

pub(super) fn pipeline(cases:&mut Cases) {
    let mut pulses=Vec::new();
    for (adapter,instruction,patch,pixel,colour) in [
        (Adapter::Reference,Instruction::Mirror,Patch::Amber,29,[255u8,180,0,255]),
        (Adapter::Percent,Instruction::Copy,Patch::Blue,2,[0,40,255,255]),
    ] {
        let settings=Spec{size:[32,16],processor:adapter,instruction:instruction.clone(),patch,..Spec::default()};
        let mut stream=Pipeline::generated(settings.clone(),activation()).unwrap();
        let mut gate=PulseUtterance::new(activation().epoch).unwrap();
        for index in 0..32 {
            let end=stream.interval(index).unwrap().end_ns;
            let frame=stream.generate(index,||end).unwrap();
            let bytes=frame.video.bytes().unwrap();
            assert_eq!(bytes[..4],colour);
            assert_eq!(bytes[8..12],[pixel,0,index as u8,255]);
            assert_eq!(frame.caption,index.to_string());
            assert_eq!(frame.score>0.9,index==30);
            if gate.accept(&frame,end,true) {
                assert_eq!(index,30);
                assert!(!gate.accept(&frame,end,true));
                pulses.push(index);
            }
        }
        let mut wrong=Pipeline::open(settings.clone(),activation(),patch.photo(),
            match adapter {
                Adapter::Reference=>Box::new(media::Percent) as Box<dyn Processor>,
                Adapter::Percent=>Box::new(media::Reference),
            }).unwrap();
        let end=wrong.interval(0).unwrap().end_ns;
        assert!(wrong.generate(0,||end).is_err());
        assert_eq!(wrong.stats().gaps,1);
        let args=json!(settings);
        let proof=json!([adapter,colour,pixel,stream.stats().passes,stream.stats().pulses]);
        for (family,key) in [("media-adapters","processor"),("media-instructions","instruction"),("media-patches","patch")] {
            let mut invalid=args.clone();
            invalid[key]=json!("retired");
            assert!(serde_json::from_value::<Spec>(invalid).is_err());
            observe(cases,family,args[key].as_str().unwrap(),&proof,"unknown configuration and incompatible processor reply");
        }
    }
    assert_eq!(pulses,[30,30]);
    observe(cases,"media-events","pulse",&json!(pulses),"repeated utterance rejected at both adapters");
}

fn snapshot(w:&mut World,call:&Call)->Value {
    for _ in 0..64 {
        match handle(w,Intent::Read(call.clone()),false) {
            Ok(value)=>return value,
            Err(reason) if reason=="Media counters unavailable"=>std::thread::yield_now(),
            Err(reason)=>panic!("{reason}"),
        }
    }
    panic!("Media counter lock did not become available");
}

pub(super) fn mounted(cases:&mut Cases) {
    let (content,block)=headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut stage=StageDouble::new(content,block,[1024.,768.]);
    install(stage.w());
    media::register_square(stage.w(),11);
    let layer=stage.w().ext::<lince_sands::sand::Presentation>().unwrap().0;
    stage.w().add_item(11,"Square",Rc::new(layer));
    stage.place(11,[0.,0.],[320.,180.],Lod::Live);
    stage.attach();
    let w=stage.w();
    let uid=subject(w,11).unwrap();
    let target=|member:&str,args:Value|Call{subject:uid.clone(),..desktop(member,args)};
    let read=target("media",Value::Null);
    let initial=snapshot(w,&read);
    assert_eq!(initial["session"]["state"],"idle");
    let mut absent=read.clone();
    absent.subject="retired".into();
    assert!(handle(w,Intent::Read(absent),false).is_err());
    let settings=Spec{size:[32,16],..Spec::default()};
    let unauthorized=Spec{source:Some("ungranted".into()),..settings.clone()};
    assert!(handle(w,Intent::Check(target("media/start",json!(unauthorized))),false).is_err());
    let mut observed=Vec::new();
    for (member,args,visible) in [
        ("media/start",json!(settings),Some(true)),("media/hide",Value::Null,Some(false)),
        ("media/show",Value::Null,Some(true)),("media/stop",Value::Null,None),
    ] {
        let call=target(member,args);
        let checked=handle(w,Intent::Check(call.clone()),false).unwrap();
        assert!(handle(w,apply(&call,json!("expired")),false).is_err());
        let done=handle(w,apply(&call,checked["guard"].clone()),false).unwrap();
        let current=snapshot(w,&read);
        assert_eq!(current["incarnation"],initial["incarnation"]);
        assert_eq!(done["outcome"]["revision"],current["revision"]);
        if let Some(shown)=visible {
            assert_eq!(current["session"]["visible"],shown);
            assert_eq!(current["session"]["audio"],"private");
            assert_eq!(current["session"]["source"],"generated-v1");
            assert_eq!(current["session"]["settings"],json!(settings));
        } else {
            assert_eq!(current["session"]["state"],"idle");
        }
        assert!(handle(w,apply(&call,checked["guard"].clone()),false).is_err());
        observed.push(current["revision"].clone());
        observe(cases,"media",member,&current,"retired and already-consumed Square revisions");
    }
    observe(cases,"desktop-reads","media",&json!(observed),"retired Square");
}
