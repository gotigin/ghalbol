use super::*;
use std::path::PathBuf;

/// Every font of the app itself, simple and variable, with and without instructions.
fn fonts() -> Vec<(PathBuf, Vec<u8>)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/ghalbol/resources/fonts");
    let mut fonts: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), std::fs::read(path).unwrap()))
        .collect();
    fonts.sort();
    fonts
}

#[test]
fn every_font_comes_back_byte_for_byte() {
    for (path, font) in fonts() {
        let packed = pack(&font);
        assert_eq!(packed[8], GLYPHS, "{} was only compressed", path.display());
        assert!(is_packed(&packed) && packed.len() < font.len() * 7 / 10, "{}", path.display());
        assert!(unpack(&packed).unwrap() == font, "{}", path.display());
    }
}

#[test]
fn other_data_is_only_compressed() {
    for data in [&b""[..], b"no font at all", &[0xff; 400]] {
        let packed = pack(data);
        assert_eq!(packed[8], WHOLE);
        assert_eq!(unpack(&packed).unwrap(), data);
    }
}

#[test]
fn damaged_data_gives_nothing() {
    let (_, font) = fonts().swap_remove(0);
    let packed = pack(&font);
    assert!(!is_packed(&font) && unpack(&font).is_none());
    for cut in (0..packed.len()).step_by(997) {
        assert!(unpack(&packed[..cut]).is_none(), "cut at {cut}");
        let mut changed = packed.clone();
        changed[cut] ^= 0x55;
        assert!(unpack(&changed).as_deref() != Some(&font[..]), "changed at {cut}");
    }
}

#[test]
fn points_of_every_size_and_direction() {
    let sizes = [0, 1, 15, 16, 17, 64, 65, 255, 256, 257, 768, 769, 1279, 1280, 4095, 4096, 32767];
    for x in sizes.iter().flat_map(|v| [*v, -v]) {
        for y in sizes.iter().flat_map(|v| [*v, -v]) {
            for on in [true, false] {
                let mut streams = Streams::default();
                put_point(&mut streams, on, x, y);
                let mut kinds = Reader { data: &streams[POINT_KINDS], at: 0 };
                let mut values = Reader { data: &streams[POINT_VALUES], at: 0 };
                assert_eq!(take_point(&mut kinds, &mut values), Some((on, x, y)));
                assert_eq!(values.at, values.data.len());
            }
        }
    }
}
