//! Native stream evidence. The payload is synthetic, the leases, quotas,
//! revocation and correlation ledger are the ones used by live streams.
use super::*;
use management::Receipts;
use nucleus::geist::{Domain,stream::{
    Capacity,Delivery,Format,Interval,Overflow,Pixel,Pool,Receive,Sample,
    replies::{Correlation,Disposition,Emission,Output,Progress,Replies}
}};

fn tick(i:u64)->Interval { Interval{epoch:1,start_ns:i,end_ns:i+1,uncertainty_ns:0} }
fn capacity(mode:Overflow)->Capacity { Capacity{items:1,bytes:64,overflow:mode} }

fn transmission(format:Format, expected:usize) -> Value {
    assert_eq!(format.layout().unwrap(),expected);
    let mut pool=Pool::new("private".into(),format.clone(),1,1,2,2*expected).unwrap();
    let quota=capacity(Overflow::Stop);
    pool.attach("subscriber".into(),quota).unwrap();
    pool.publish(tick(0),|buf|{buf.fill(17);Ok(())}).unwrap();
    let lease=pool.take("subscriber").unwrap();
    let reference=lease.description().clone();
    assert_eq!(reference.format,format);
    let domain=Domain::Media(format);
    domain.validate().unwrap();
    assert!(domain.accepts(&json!(reference)));
    let mut rejected=reference.clone();
    rejected.generation=0;
    assert!(!domain.accepts(&json!(rejected)));
    assert!(lease.resolve(&rejected,1,1,2).is_none());
    let bytes=lease.resolve(&reference,1,1,2).unwrap();
    assert_eq!(bytes,vec![17u8;expected]);
    let digest=nucleus::fact::sha256_hex(bytes);
    pool.revoke();
    assert!(lease.bytes().is_none());
    json!({"kind":"leased payload","bytes":expected,"digest":digest,
        "format":reference.format,"refusal":"wrong generation and revoked lease"})
}

fn pressure(out:&mut Receipts) {
    let clip=Format::Clip{codec:"test".into(),bytes:4,duration_ns:1};
    for mode in [Overflow::Latest,Overflow::Gap,Overflow::Stop] {
        let mut pool=Pool::new("preview".into(),clip.clone(),1,1,2,8).unwrap();
        let quota=capacity(mode);
        pool.attach("target".into(),quota.clone()).unwrap();
        assert!(pool.attach("target".into(),quota).is_err());
        for i in 1..=2 {
            pool.publish(tick(i),|buf|{buf.fill(i as u8);Ok(())}).unwrap();
        }
        let delivered=pool.take("target").unwrap();
        let seq=delivered.description().sequence;
        assert_eq!(seq,if mode==Overflow::Latest{2}else{1});
        assert_eq!(delivered.bytes().unwrap()[0],seq as u8);
        drop(delivered);
        let counts=pool.counts("target").unwrap();
        match mode {
            Overflow::Latest=>{
                assert_eq!(counts.skipped,1);
                assert!(matches!(pool.take("target"),Err(Receive::Empty)));
            }
            Overflow::Gap|Overflow::Stop=>{
                assert_eq!(counts.gaps,1);
                assert!(matches!(pool.take("target"),Err(Receive::Gap)));
                if mode==Overflow::Stop {
                    assert!(matches!(pool.take("target"),Err(Receive::End)));
                } else {
                    pool.publish(tick(3),|_|Ok(())).unwrap();
                    assert_eq!(pool.take("target").unwrap().description().sequence,3);
                }
            }
        }
        out.insert(format!("overflow/{}",json!(mode).as_str().unwrap()),json!({
            "kind":"bounded consumer","sequence":seq,"gaps":counts.gaps,"skipped":counts.skipped,
            "refusal":"duplicate consumer and actual saturation"}));
    }
    for mode in [Delivery::Value,Delivery::Event,Delivery::Window,Delivery::Stream] {
        let mut quota=capacity(Overflow::Stop);
        quota.validate(mode).unwrap();
        if mode==Delivery::Event { quota.overflow=Overflow::Latest; } else { quota.items=0; }
        assert!(quota.validate(mode).is_err());
        out.insert(format!("delivery/{}",json!(mode).as_str().unwrap()),json!({
            "kind":"delivery quota","mode":mode,"refusal":"invalid delivery reservation"}));
    }
}

pub(super) fn exercise(out:&mut Receipts) {
    for (pixels,bpp) in [(Pixel::Rgba8,4),(Pixel::Bgra8,4),(Pixel::Rgb8,3),(Pixel::Luma8,1)] {
        let format=Format::Image{width:2,height:3,stride:2*bpp,pixels,colour:"sRGB".into(),turns:0};
        let mut invalid=format.clone();
        if let Format::Image{stride,..}=&mut invalid {*stride-=1;}
        assert!(invalid.layout().is_err());
        let receipt=transmission(format,(6*bpp) as usize);
        if pixels==Pixel::Rgba8 {
            out.insert("media-formats/image".into(),receipt.clone());
            out.insert("domains/media".into(),receipt.clone());
        }
        out.insert(format!("media-pixels/{}",json!(pixels).as_str().unwrap()),receipt);
    }
    for (sample,bytes) in [(Sample::F32Le,4),(Sample::I16Le,2)] {
        let format=Format::Audio{rate:48000,channels:2,frames:4,sample};
        let receipt=transmission(format,8*bytes);
        if sample==Sample::F32Le { out.insert("media-formats/audio".into(),receipt.clone()); }
        out.insert(format!("media-samples/{}",json!(sample).as_str().unwrap()),receipt);
    }
    out.insert("media-formats/clip".into(),transmission(
        Format::Clip{bytes:12,duration_ns:1,codec:"test".into()},12));
    pressure(out);
    let output=Output{stream:"private".into(),port:"caption".into(),generation:7,calibration:1,epoch:1};
    for (name,status,expected) in [
        ("partial",Progress::Partial{ordinal:1},Disposition::DisplayOnly),
        ("final",Progress::Final,Disposition::Complete),
        ("failed",Progress::Failed,Disposition::Unavailable),
        ("cancelled",Progress::Cancelled,Disposition::Unavailable),
    ] {
        let mut replies=Replies::new(output.clone(),1).unwrap();
        let correlation=Correlation{decision:1,first:1,after:2,captured:tick(1)};
        replies.begin(correlation,2,5).unwrap();
        let reply=Emission{output:output.clone(),correlation,status,sequence:1};
        let disposition=replies.receive(&reply,3).unwrap();
        assert_eq!(disposition,expected);
        assert!(replies.receive(&reply,3).is_err());
        out.insert(format!("media-progress/{name}"),json!({
            "kind":"correlated response","observed":format!("{disposition:?}"),
            "refusal":"duplicate response"}));
    }
}
