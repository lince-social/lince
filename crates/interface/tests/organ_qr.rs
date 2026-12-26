use engine::pairing::{EnrolmentInvite, PairingInvite, decode_qr, decode_qr_luma};
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::io::Cursor;

fn read_back(text: &str) -> String {
    let (width, pixels) = lince_presentation_models::qr::pixels(text).unwrap();
    let image = DynamicImage::ImageRgba8(RgbaImage::from_raw(width, width, pixels).unwrap());
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).unwrap();
    let file = decode_qr(png.get_ref()).unwrap().unwrap();
    let frame = image.rotate90().to_luma8();
    let camera = decode_qr_luma(width, width, frame.into_raw())
        .unwrap()
        .unwrap();
    assert_eq!(file, text);
    assert_eq!(camera, text);
    camera
}

#[test]
fn pairing_and_enrolment_keep_their_meaning_through_the_display_and_both_scan_paths() {
    let pairing = PairingInvite {
        node_id: "disposable-peer".into(),
        label: Some("Luna | escritório".into()),
        root_key: Some("aGVsbG8=".into()),
        addrs: vec!["127.0.0.1:4433".into(), "[::1]:4433".into()],
    };
    let enrolment = EnrolmentInvite {
        node_id: pairing.node_id.clone(),
        organ_uid: "disposable-organ".into(),
        root_key: pairing.root_key.clone().unwrap(),
        token: "disposable-invitation".into(),
        addrs: pairing.addrs.clone(),
    };
    let contact = read_back(&pairing.encode());
    let device = read_back(&enrolment.encode());
    assert_eq!(PairingInvite::decode(&contact).unwrap(), pairing);
    assert_eq!(EnrolmentInvite::decode(&device).unwrap(), enrolment);
    assert!(PairingInvite::decode(&device).is_err());
    assert!(EnrolmentInvite::decode(&contact).is_err());
}

#[test]
fn a_blank_frame_yields_no_invitation_and_an_incomplete_frame_is_rejected() {
    assert_eq!(
        decode_qr_luma(240, 240, vec![255; 240 * 240]).unwrap(),
        None
    );
    assert!(decode_qr_luma(240, 240, vec![255; 240]).is_err());
}
