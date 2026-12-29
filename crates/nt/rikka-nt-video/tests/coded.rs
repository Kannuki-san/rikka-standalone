use rikka_nt_video::{Bitstream, Info, Parameters, Picture, Profile, Request, Slicing};
use rikka_vulkan::vk;

struct Record(Vec<u8>);

impl Record {
    fn new(len: usize) -> Self {
        Self(vec![0; len])
    }

    fn bytes(mut self, at: usize, bytes: &[u8]) -> Self {
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
        self
    }

    fn half(self, at: usize, value: u16) -> Self {
        self.bytes(at, &value.to_le_bytes())
    }

    fn word(self, at: usize, value: u32) -> Self {
        self.bytes(at, &value.to_le_bytes())
    }
}

fn read(profile: Profile, parameters: &[u8], bitstream: &Bitstream) -> Option<Picture> {
    let request = Request {
        parameters,
        matrices: None,
        bitstream,
    };
    Picture::read(profile, request, &|_| None)
}

fn stream(data: &[u8]) -> Bitstream {
    Bitstream {
        data: data.to_vec(),
        pieces: vec![(0, data.len() as u32)],
    }
}

const NOBODY: u8 = 0xff;

fn h264() -> Record {
    const IS_REFERENCE: u16 = 1 << 6;
    const ONLY_FRAMES: u16 = 1 << 12;
    const IN_420: u16 = 1 << 4;
    Record::new(1040)
        .half(0, 79)
        .half(2, 44)
        .bytes(4, &[3])
        .half(6, IN_420 | IS_REFERENCE | ONLY_FRAMES)
        .bytes(16, &[NOBODY; 16])
}

#[test]
fn a_picture_of_h264_keeps_its_size_and_references() {
    let given = h264()
        .bytes(16, &[2, 0x85])
        .word(40, 100)
        .word(44, 101)
        .half(176, 7)
        .half(178, 1)
        .word(208, 0b1011)
        .half(214, 9);
    let picture = read(Profile::H264, &given.0, &stream(&[0, 0, 1, 0x41, 0x9a])).unwrap();
    assert_eq!((picture.surface, picture.size), (3, [1280, 720]));
    let [short, long] = &picture.references[..] else {
        panic!("{:?}", picture.references);
    };
    let (Info::H264(first), Info::H264(second)) = (short.info, long.info) else {
        panic!("wrong kind");
    };
    assert_eq!((short.surface, first.frame_num), (2, 7));
    assert_eq!(first.pic_order_cnt, [100, 101]);
    assert_eq!(first.flags, vk::DecodeH264ReferenceInfoFlags::default());
    assert_eq!((long.surface, second.frame_num), (5, 1));
    let flags = vk::DecodeH264ReferenceInfoFlags::default()
        .used_for_long_term_reference(true)
        .bottom_field_flag(true);
    assert_eq!(second.flags, flags);
    let Parameters::H264(parameters) = picture.parameters else {
        panic!("wrong kind");
    };
    assert_eq!(parameters.sequence.pic_height_in_map_units_minus1, 44);
    assert_eq!(parameters.info.frame_num, 9);
    let flags = vk::DecodeH264PictureInfoFlags::default().is_reference(true);
    assert_eq!(parameters.info.flags, flags);
    assert_eq!(parameters.matrices.scaling_list8x8[1], [16; 64]);
}

#[test]
fn a_new_sequence_of_h264_is_found_in_the_slice() {
    let slice = [0, 0, 1, 0x65, 0b1000_1000, 0b1000_0011, 0];
    let picture = read(Profile::H264, &h264().0, &stream(&slice)).unwrap();
    let Parameters::H264(parameters) = picture.parameters else {
        panic!("wrong kind");
    };
    let flags = vk::DecodeH264PictureInfoFlags::default()
        .is_reference(true)
        .idr_pic_flag(true);
    assert_eq!(parameters.info.flags, flags);
    assert_eq!(parameters.info.idr_pic_id, 2);
}

#[test]
fn a_second_field_refers_to_its_own_picture() {
    const IS_FIELD: u16 = 1;
    const IN_420: u16 = 1 << 4;
    let given = h264()
        .half(2, 67)
        .half(6, IS_FIELD | IN_420)
        .bytes(4, &[0x83])
        .bytes(16, &[3])
        .word(208, 0b01);
    let picture = read(Profile::H264, &given.0, &stream(&[0, 0, 1, 1])).unwrap();
    assert_eq!(picture.surface, 3);
    let Parameters::H264(parameters) = picture.parameters else {
        panic!("wrong kind");
    };
    assert!(parameters.is_second_field);
    let flags = vk::DecodeH264PictureInfoFlags::default()
        .field_pic_flag(true)
        .bottom_field_flag(true)
        .complementary_field_pair(true);
    assert_eq!(parameters.info.flags, flags);
    assert_eq!(parameters.sequence.pic_height_in_map_units_minus1, 33);
}

#[test]
fn a_picture_of_hevc_names_surfaces_in_its_lists() {
    const IN_420: u16 = 1;
    const TEN_BITS: u16 = 2 << 3 | 2 << 6;
    let given = Record::new(232)
        .half(0, 240)
        .half(2, 135)
        .half(4, IN_420 | TEN_BITS)
        .bytes(6, &[4])
        .word(120, 32)
        .bytes(124, &[NOBODY; 15])
        .bytes(124, &[6, 0x87])
        .word(140, 30)
        .word(144, 16)
        .bytes(200, &[NOBODY; 24])
        .bytes(200, &[0])
        .bytes(216, &[1]);
    let picture = read(Profile::HevcMain10, &given.0, &stream(&[0, 0, 1])).unwrap();
    assert_eq!((picture.surface, picture.size), (4, [1920, 1080]));
    let Parameters::Hevc(parameters) = &picture.parameters else {
        panic!("wrong kind");
    };
    assert_eq!(parameters.before[..2], [Some(6), None]);
    assert_eq!(parameters.long[..2], [Some(7), None]);
    assert_eq!(parameters.sequence.bit_depth_luma_minus8, 2);
    assert_eq!(parameters.info.pic_order_cnt_val, 32);
    let Info::Hevc(long) = picture.references[1].info else {
        panic!("wrong kind");
    };
    assert_eq!(long.pic_order_cnt_val, 16);
    let flags = vk::DecodeH265ReferenceInfoFlags::default().used_for_long_term_reference(true);
    assert_eq!(long.flags, flags);
}

fn vp9(is_inter: u16) -> Record {
    const SUBSAMPLED: u16 = 0b11 << 3;
    Record::new(208)
        .bytes(0, &[1])
        .half(2, is_inter | SUBSAMPLED | 1 << 1)
        .word(4, 640)
        .word(8, 360)
        .bytes(16, &[NOBODY; 8])
        .bytes(88, &[NOBODY; 3])
        .half(194, 18)
        .half(196, 100)
}

#[test]
fn a_picture_of_vp9_tells_what_it_replaces() {
    let coded = [0b1000_0110, 0b0000_0010, 0b0100_0000];
    let given = vp9(1)
        .bytes(16, &[4, 4, 2])
        .bytes(88, &[4, 2, 4])
        .bytes(91, &[0, 0, 1, 0]);
    let picture = read(Profile::Vp9, &given.0, &stream(&coded)).unwrap();
    let surfaces: Vec<u8> = picture.references.iter().map(|one| one.surface).collect();
    assert_eq!(surfaces, [4, 2]);
    let Parameters::Vp9(parameters) = picture.parameters else {
        panic!("wrong kind");
    };
    assert_eq!(parameters.info.refresh_frame_flags, 0b0000_1001);
    assert_eq!(parameters.info.ref_frame_sign_bias_mask, 0b0100);
    assert_eq!(parameters.names, [Some(4), Some(2), Some(4)]);
    assert_eq!(parameters.offsets, [18, 118]);
}

#[test]
fn a_key_picture_of_vp9_replaces_everything() {
    let picture = read(Profile::Vp9, &vp9(0).0, &stream(&[0b1000_0010, 0])).unwrap();
    let Parameters::Vp9(parameters) = picture.parameters else {
        panic!("wrong kind");
    };
    assert_eq!(parameters.info.refresh_frame_flags, 0xff);
    assert_eq!(parameters.names, [None; 3]);
}

fn av1(kind: u8) -> Record {
    const SUBSAMPLED: u8 = 0b11 << 4;
    let mut given = Record::new(912)
        .word(0, 1920)
        .word(4, 1080)
        .bytes(16, &[2, 8, 8, 0, 2, 1])
        .half(24, 15)
        .half(26, 15)
        .half(152, 17)
        .bytes(284, &[kind | SUBSAMPLED, 7, 10, 7])
        .bytes(540, &[NOBODY; 8]);
    for name in 0..7 {
        given = given.bytes(288 + name * 36 + 33, &[name as u8]);
    }
    given
}

#[test]
fn a_picture_of_av1_is_divided_into_tiles() {
    let picture = read(Profile::Av1, &av1(0).0, &stream(&[0; 4])).unwrap();
    let Parameters::Av1(parameters) = picture.parameters else {
        panic!("wrong kind");
    };
    assert_eq!(parameters.tiles.column_starts, [0, 240, 480]);
    assert_eq!(parameters.tiles.row_starts, [0, 270]);
    assert_eq!(parameters.tiles.widths, [14, 14]);
    assert_eq!(parameters.info.refresh_frame_flags, 0xff);
    assert_eq!(parameters.names, [None; 7]);
}

#[test]
fn a_picture_of_av1_knows_the_order_of_others() {
    const HAS_SKIP_MODE: u32 = 1 << 19;
    let key = read(Profile::Av1, &av1(0).0, &stream(&[0; 4])).unwrap();
    let shown_at = |order: u8| {
        let Info::Av1(mut info) = key.info else {
            panic!("wrong kind");
        };
        info.order_hint = order;
        Info::Av1(info)
    };
    let given = av1(1)
        .word(280, HAS_SKIP_MODE)
        .bytes(540, &[0, 1, 0, 0, 5, 5, 5, 5]);
    let known = |surface: u8| match surface {
        0 => Some(shown_at(8)),
        1 => Some(shown_at(4)),
        5 => Some(shown_at(16)),
        _ => None,
    };
    let bitstream = stream(&[0; 4]);
    let request = Request {
        parameters: &given.0,
        matrices: None,
        bitstream: &bitstream,
    };
    let picture = Picture::read(Profile::Av1, request, &known).unwrap();
    assert_eq!(picture.references.len(), 3);
    let Parameters::Av1(parameters) = &picture.parameters else {
        panic!("wrong kind");
    };
    assert_eq!(parameters.info.order_hints, [0, 8, 4, 8, 8, 16, 16, 16]);
    assert_eq!(parameters.info.skip_mode_frame, [1, 5]);
    let Info::Av1(own) = picture.info else {
        panic!("wrong kind");
    };
    assert_eq!(own.ref_frame_sign_bias, 0b1110_0000);
}

#[test]
fn too_little_is_no_picture() {
    for profile in Profile::ALL {
        assert!(read(profile, &[0; 40], &stream(&[0; 4])).is_none());
        let identifier = profile.identifier();
        assert_eq!(Profile::from_identifier(&identifier), Some(profile));
    }
}

fn slice(offset: u32, len: u32, chopped: u16) -> Vec<u8> {
    Record::new(10)
        .word(0, offset)
        .word(4, len)
        .half(8, chopped)
        .0
}

#[test]
fn slices_are_gathered_and_joined() {
    let mut whole = Bitstream::default();
    let slices = [slice(1, 2, 0), slice(4, 2, 1), slice(100, 2, 0)].concat();
    whole.add(Slicing::SHORT, &slices, &[0, 1, 2, 3, 4, 5]);
    whole.add(Slicing::SHORT, &slice(0, 1, 2), &[6]);
    assert_eq!(whole.data, [1, 2, 4, 5, 6]);
    assert_eq!(whole.pieces, [(0, 2), (2, 3)]);
}

#[test]
fn tiles_come_in_their_order() {
    let tile = |offset, row, column| {
        Record::new(16)
            .word(0, offset)
            .word(4, 1)
            .half(8, row)
            .half(10, column)
            .0
    };
    let mut whole = Bitstream::default();
    let tiles = [tile(2, 1, 0), tile(1, 0, 1), tile(0, 0, 0)].concat();
    whole.add(Slicing::Tiles, &tiles, &[7, 8, 9]);
    assert_eq!(whole.data, [7, 8, 9]);
}
