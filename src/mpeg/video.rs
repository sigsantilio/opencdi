// MPEG-1 video decoder.
//
// Ported to Rust from PL_MPEG (https://github.com/phoboslab/pl_mpeg) by Dominic
// Szablewski, originally MIT licensed; itself inspired by Zoltan Korandi's Java
// MPEG-1 decoder. Decodes an MPEG-1 video elementary stream into YCrCb frames.

use super::buffer::Buffer;

const PICTURE_TYPE_INTRA: i32 = 1;
const PICTURE_TYPE_PREDICTIVE: i32 = 2;
const PICTURE_TYPE_B: i32 = 3;

const START_SEQUENCE: i32 = 0xB3;
const START_SEQUENCE_END: i32 = 0xB7;
const START_SLICE_FIRST: i32 = 0x01;
const START_SLICE_LAST: i32 = 0xAF;
const START_PICTURE: i32 = 0x00;
const START_EXTENSION: i32 = 0xB5;
const START_USER_DATA: i32 = 0xB2;
const START_GOP: i32 = 0xB8;

fn is_slice_start_code(c: i32) -> bool {
    (START_SLICE_FIRST..=START_SLICE_LAST).contains(&c)
}

const PIXEL_ASPECT_RATIO: [f64; 14] = [
    1.0000, 0.6735, 0.7031, 0.7615, 0.8055, 0.8437, 0.8935, 0.9157, 0.9815, 1.0255, 1.0695, 1.0950,
    1.1575, 1.2051,
];

const PICTURE_RATE: [f64; 16] = [
    0.000, 23.976, 24.000, 25.000, 29.970, 30.000, 50.000, 59.940, 60.000, 0.000, 0.000, 0.000,
    0.000, 0.000, 0.000, 0.000,
];

const ZIG_ZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const INTRA_QUANT_MATRIX: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

const NON_INTRA_QUANT_MATRIX: [u8; 64] = [16; 64];

/// Scale of each transform row and column, taken out of the transform itself: 1 for the first, cos(k * pi / 16) * sqrt(2) for the others.
const IDCT_SCALE: [f32; 8] = [1.0, 1.387_039_8, 1.306_563, 1.175_875_6, 1.0, 0.785_694_96, 0.541_196_1, 0.275_899_38];

const PREMULTIPLIER_MATRIX: [f32; 64] = {
    let mut m = [0.0; 64];
    let mut i = 0;
    while i < 64 {
        m[i] = IDCT_SCALE[i / 8] * IDCT_SCALE[i % 8] / 8.0;
        i += 1;
    }
    m
};

// VLC tables. Each entry is (index, value): index > 0 points to the next node
// (`index + bit`), index <= 0 terminates with `value`.

const MACROBLOCK_ADDRESS_INCREMENT: &[(i16, i16)] = &[
    (2, 0),
    (0, 1),
    (4, 0),
    (6, 0),
    (8, 0),
    (10, 0),
    (0, 3),
    (0, 2),
    (12, 0),
    (14, 0),
    (0, 5),
    (0, 4),
    (16, 0),
    (18, 0),
    (0, 7),
    (0, 6),
    (20, 0),
    (22, 0),
    (24, 0),
    (26, 0),
    (28, 0),
    (30, 0),
    (32, 0),
    (34, 0),
    (36, 0),
    (38, 0),
    (0, 9),
    (0, 8),
    (-1, 0),
    (40, 0),
    (-1, 0),
    (42, 0),
    (44, 0),
    (46, 0),
    (0, 15),
    (0, 14),
    (0, 13),
    (0, 12),
    (0, 11),
    (0, 10),
    (48, 0),
    (50, 0),
    (52, 0),
    (54, 0),
    (56, 0),
    (58, 0),
    (60, 0),
    (62, 0),
    (64, 0),
    (-1, 0),
    (-1, 0),
    (66, 0),
    (68, 0),
    (70, 0),
    (72, 0),
    (74, 0),
    (76, 0),
    (78, 0),
    (0, 21),
    (0, 20),
    (0, 19),
    (0, 18),
    (0, 17),
    (0, 16),
    (0, 35),
    (-1, 0),
    (-1, 0),
    (0, 34),
    (0, 33),
    (0, 32),
    (0, 31),
    (0, 30),
    (0, 29),
    (0, 28),
    (0, 27),
    (0, 26),
    (0, 25),
    (0, 24),
    (0, 23),
    (0, 22),
];

const MACROBLOCK_TYPE_INTRA: &[(i16, i16)] = &[(2, 0), (0, 0x01), (-1, 0), (0, 0x11)];

const MACROBLOCK_TYPE_PREDICTIVE: &[(i16, i16)] = &[
    (2, 0),
    (0, 0x0a),
    (4, 0),
    (0, 0x02),
    (6, 0),
    (0, 0x08),
    (8, 0),
    (10, 0),
    (12, 0),
    (0, 0x12),
    (0, 0x1a),
    (0, 0x01),
    (-1, 0),
    (0, 0x11),
];

const MACROBLOCK_TYPE_B: &[(i16, i16)] = &[
    (2, 0),
    (4, 0),
    (6, 0),
    (8, 0),
    (0, 0x0c),
    (0, 0x0e),
    (10, 0),
    (12, 0),
    (0, 0x04),
    (0, 0x06),
    (14, 0),
    (16, 0),
    (0, 0x08),
    (0, 0x0a),
    (18, 0),
    (20, 0),
    (0, 0x1e),
    (0, 0x01),
    (-1, 0),
    (0, 0x11),
    (0, 0x16),
    (0, 0x1a),
];

fn macroblock_type_table(picture_type: i32) -> &'static [(i16, i16)] {
    match picture_type {
        PICTURE_TYPE_INTRA => MACROBLOCK_TYPE_INTRA,
        PICTURE_TYPE_PREDICTIVE => MACROBLOCK_TYPE_PREDICTIVE,
        _ => MACROBLOCK_TYPE_B,
    }
}

const CODE_BLOCK_PATTERN: &[(i16, i16)] = &[
    (2, 0),
    (4, 0),
    (6, 0),
    (8, 0),
    (10, 0),
    (12, 0),
    (14, 0),
    (16, 0),
    (18, 0),
    (20, 0),
    (22, 0),
    (24, 0),
    (26, 0),
    (0, 60),
    (28, 0),
    (30, 0),
    (32, 0),
    (34, 0),
    (36, 0),
    (38, 0),
    (40, 0),
    (42, 0),

(44, 0),
    (46, 0),
    (0, 32),
    (0, 16),
    (0, 8),
    (0, 4),
    (48, 0),
    (50, 0),
    (52, 0),
    (54, 0),
    (56, 0),
    (58, 0),
    (60, 0),
    (62, 0),
    (0, 62),
    (0, 2),
    (0, 61),
    (0, 1),
    (0, 56),
    (0, 52),
    (0, 44),
    (0, 28),
    (0, 40),
    (0, 20),
    (0, 48),
    (0, 12),
    (64, 0),
    (66, 0),
    (68, 0),
    (70, 0),
    (72, 0),
    (74, 0),
    (76, 0),
    (78, 0),
    (80, 0),
    (82, 0),
    (84, 0),
    (86, 0),
    (0, 63),
    (0, 3),
    (0, 36),
    (0, 24),
    (88, 0),
    (90, 0),
    (92, 0),
    (94, 0),
    (96, 0),
    (98, 0),
    (100, 0),
    (102, 0),
    (104, 0),
    (106, 0),
    (108, 0),
    (110, 0),
    (112, 0),
    (114, 0),
    (116, 0),
    (118, 0),
    (0, 34),
    (0, 18),
    (0, 10),
    (0, 6),
    (0, 33),
    (0, 17),
    (0, 9),
    (0, 5),
    (-1, 0),
    (120, 0),
    (122, 0),
    (124, 0),
    (0, 58),
    (0, 54),
    (0, 46),
    (0, 30),
    (0, 57),
    (0, 53),
    (0, 45),
    (0, 29),
    (0, 38),
    (0, 26),
    (0, 37),
    (0, 25),
    (0, 43),
    (0, 23),
    (0, 51),
    (0, 15),
    (0, 42),
    (0, 22),
    (0, 50),
    (0, 14),
    (0, 41),
    (0, 21),
    (0, 49),
    (0, 13),
    (0, 35),
    (0, 19),
    (0, 11),
    (0, 7),
    (0, 39),
    (0, 27),
    (0, 59),
    (0, 55),
    (0, 47),
    (0, 31),
];

const MOTION: &[(i16, i16)] = &[
    (2, 0),
    (0, 0),
    (4, 0),
    (6, 0),
    (8, 0),
    (10, 0),
    (0, 1),
    (0, -1),
    (12, 0),
    (14, 0),
    (0, 2),
    (0, -2),
    (16, 0),
    (18, 0),
    (0, 3),
    (0, -3),
    (20, 0),
    (22, 0),
    (24, 0),
    (26, 0),
    (-1, 0),
    (28, 0),
    (30, 0),
    (32, 0),
    (34, 0),
    (36, 0),
    (0, 4),
    (0, -4),
    (-1, 0),
    (38, 0),
    (40, 0),
    (42, 0),
    (0, 7),
    (0, -7),
    (0, 6),
    (0, -6),
    (0, 5),
    (0, -5),
    (44, 0),
    (46, 0),
    (48, 0),
    (50, 0),
    (52, 0),
    (54, 0),
    (56, 0),
    (58, 0),
    (60, 0),
    (62, 0),
    (64, 0),
    (66, 0),
    (0, 10),
    (0, -10),
    (0, 9),
    (0, -9),
    (0, 8),
    (0, -8),
    (0, 16),
    (0, -16),
    (0, 15),
    (0, -15),
    (0, 14),
    (0, -14),
    (0, 13),
    (0, -13),
    (0, 12),
    (0, -12),
    (0, 11),
    (0, -11),
];

const DCT_SIZE_LUMINANCE: &[(i16, i16)] = &[
    (2, 0),
    (4, 0),
    (0, 1),
    (0, 2),
    (6, 0),
    (8, 0),
    (0, 0),
    (0, 3),
    (0, 4),
    (10, 0),
    (0, 5),
    (12, 0),
    (0, 6),
    (14, 0),
    (0, 7),
    (16, 0),
    (0, 8),
    (-1, 0),
];

const DCT_SIZE_CHROMINANCE: &[(i16, i16)] = &[
    (2, 0),
    (4, 0),
    (0, 0),
    (0, 1),
    (0, 2),
    (6, 0),
    (0, 3),
    (8, 0),
    (0, 4),
    (10, 0),
    (0, 5),
    (12, 0),
    (0, 6),
    (14, 0),
    (0, 7),
    (16, 0),
    (0, 8),
    (-1, 0),
];

fn dct_size_table(plane_index: usize) -> &'static [(i16, i16)] {
    if plane_index == 0 {
        DCT_SIZE_LUMINANCE
    } else {
        DCT_SIZE_CHROMINANCE
    }
}

// dct_coeff bitmap: 0xff00 run, 0x00ff level. Values are unsigned; the sign bit
// follows in the stream. 0xffff = escape.
const DCT_COEFF: &[(i16, u16)] = &[
    (2, 0),
    (0, 0x0001),
    (4, 0),
    (6, 0),
    (8, 0),
    (10, 0),
    (12, 0),
    (0, 0x0101),
    (14, 0),
    (16, 0),
    (18, 0),
    (20, 0),
    (0, 0x0002),
    (0, 0x0201),
    (22, 0),
    (24, 0),
    (26, 0),
    (28, 0),
    (30, 0),
    (0, 0x0003),
    (0, 0x0401),
    (0, 0x0301),
    (32, 0),
    (0, 0xffff),
    (34, 0),
    (36, 0),
    (0, 0x0701),
    (0, 0x0601),
    (0, 0x0102),
    (0, 0x0501),
    (38, 0),
    (40, 0),
    (42, 0),
    (44, 0),
    (0, 0x0202),
    (0, 0x0901),
    (0, 0x0004),
    (0, 0x0801),
    (46, 0),
    (48, 0),
    (50, 0),
    (52, 0),
    (54, 0),
    (56, 0),
    (58, 0),
    (60, 0),
    (0, 0x0d01),
    (0, 0x0006),
    (0, 0x0c01),
    (0, 0x0b01),
    (0, 0x0302),
    (0, 0x0103),
    (0, 0x0005),
    (0, 0x0a01),
    (62, 0),
    (64, 0),
    (66, 0),
    (68, 0),
    (70, 0),
    (72, 0),
    (74, 0),
    (76, 0),
    (78, 0),
    (80, 0),
    (82, 0),
    (84, 0),
    (86, 0),
    (88, 0),
    (90, 0),
    (92, 0),
    (0, 0x1001),
    (0, 0x0502),
    (0, 0x0007),
    (0, 0x0203),
    (0, 0x0104),
    (0, 0x0f01),
    (0, 0x0e01),
    (0, 0x0402),
    (94, 0),
    (96, 0),
    (98, 0),
    (100, 0),
    (102, 0),
    (104, 0),
    (106, 0),
    (108, 0),
    (110, 0),
    (112, 0),
    (114, 0),
    (116, 0),
    (118, 0),
    (120, 0),
    (122, 0),

(124, 0),
    (-1, 0),
    (126, 0),
    (128, 0),
    (130, 0),
    (132, 0),
    (134, 0),
    (136, 0),
    (138, 0),
    (140, 0),
    (142, 0),
    (144, 0),
    (146, 0),
    (148, 0),
    (150, 0),
    (152, 0),
    (154, 0),
    (0, 0x000b),
    (0, 0x0802),
    (0, 0x0403),
    (0, 0x000a),
    (0, 0x0204),
    (0, 0x0702),
    (0, 0x1501),
    (0, 0x1401),
    (0, 0x0009),
    (0, 0x1301),
    (0, 0x1201),
    (0, 0x0105),
    (0, 0x0303),
    (0, 0x0008),
    (0, 0x0602),
    (0, 0x1101),
    (156, 0),
    (158, 0),
    (160, 0),
    (162, 0),
    (164, 0),
    (166, 0),
    (168, 0),
    (170, 0),
    (172, 0),
    (174, 0),
    (176, 0),
    (178, 0),
    (180, 0),
    (182, 0),
    (0, 0x0a02),
    (0, 0x0902),
    (0, 0x0503),
    (0, 0x0304),
    (0, 0x0205),
    (0, 0x0107),
    (0, 0x0106),
    (0, 0x000f),
    (0, 0x000e),
    (0, 0x000d),
    (0, 0x000c),
    (0, 0x1a01),
    (0, 0x1901),
    (0, 0x1801),
    (0, 0x1701),
    (0, 0x1601),
    (184, 0),
    (186, 0),
    (188, 0),
    (190, 0),
    (192, 0),
    (194, 0),
    (196, 0),
    (198, 0),
    (200, 0),
    (202, 0),
    (204, 0),
    (206, 0),
    (0, 0x001f),
    (0, 0x001e),
    (0, 0x001d),
    (0, 0x001c),
    (0, 0x001b),
    (0, 0x001a),
    (0, 0x0019),
    (0, 0x0018),
    (0, 0x0017),
    (0, 0x0016),
    (0, 0x0015),
    (0, 0x0014),
    (0, 0x0013),
    (0, 0x0012),
    (0, 0x0011),
    (0, 0x0010),
    (208, 0),
    (210, 0),
    (212, 0),
    (214, 0),
    (216, 0),
    (218, 0),
    (220, 0),
    (222, 0),
    (0, 0x0028),
    (0, 0x0027),
    (0, 0x0026),
    (0, 0x0025),
    (0, 0x0024),
    (0, 0x0023),
    (0, 0x0022),
    (0, 0x0021),
    (0, 0x0020),
    (0, 0x010e),
    (0, 0x010d),
    (0, 0x010c),
    (0, 0x010b),
    (0, 0x010a),
    (0, 0x0109),
    (0, 0x0108),
    (0, 0x0112),
    (0, 0x0111),
    (0, 0x0110),
    (0, 0x010f),
    (0, 0x0603),
    (0, 0x1002),
    (0, 0x0f02),
    (0, 0x0e02),
    (0, 0x0d02),
    (0, 0x0c02),
    (0, 0x0b02),
    (0, 0x1f01),
    (0, 0x1e01),
    (0, 0x1d01),
    (0, 0x1c01),
    (0, 0x1b01),
];

/// A decoded image plane (Y, Cr or Cb). Size is rounded up to whole macroblocks.

# [derive(Clone, Default)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// A decoded YCrCb frame. `width`/`height` are the display size; the planes may
/// be larger (rounded up to the nearest macroblock).

# [derive(Clone, Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub temporal_reference: u16,
    pub picture_type: u8,
    pub y: Plane,
    pub cr: Plane,
    pub cb: Plane,
}

#[derive(Default, Clone, Copy)]
pub struct Motion {
    pub full_px: bool,
    pub is_set: bool,
    pub r_size: i32,
    pub h: i32,
    pub v: i32,
}

fn clamp_u8(n: i32) -> u8 {
    n.clamp(0, 255) as u8
}

/// MPEG-1 video decoder over an in-memory elementary stream.
#[derive(Clone)]
pub struct Video {
    pub buffer: Buffer,
    pub framerate: f64,
    pub pixel_aspect_ratio: f64,
    pub time: f64,
    pub last_frame_time: f64,
    pub frames_decoded: i64,

    pub width: usize,
    pub height: usize,
    pub mb_width: usize,
    pub mb_height: usize,
    pub mb_size: usize,
    pub luma_width: usize,
    pub luma_height: usize,
    pub chroma_width: usize,
    pub chroma_height: usize,

    pub start_code: i32,
    pub temporal_reference: u16,
    pub picture_type: i32,

    pub motion_forward: Motion,
    pub motion_backward: Motion,

    pub has_sequence_header: bool,

    pub quantizer_scale: i32,
    pub slice_begin: bool,
    pub macroblock_address: i32,
    pub mb_row: usize,
    pub mb_col: usize,

    pub macroblock_type: i32,
    pub macroblock_intra: bool,

    pub dc_predictor: [i32; 3],

    pub frames: Vec<Frame>,
    pub cur: usize,
    pub fwd: usize,
    pub bwd: usize,

    pub block_data: [i32; 64],
    pub intra_quant_matrix: [u8; 64],
    pub non_intra_quant_matrix: [u8; 64],

    pub has_reference_frame: bool,
    pub has_fwd_reference: bool,
    pub assume_no_b_frames: bool,
    pub emitted_initial_ref: bool,
    pub flush_single: bool,
    pub fallback_width: usize,
    pub fallback_height: usize,
    pub fallback_fps: f64,
    pub fallback_par: f64,
    /// Set when an MPEG-1 sequence_end_code (00 00 01 B7) has been received
    /// and not yet reported to the host.
    pub sequence_end_seen: bool,
    pub sequence_header_seen: bool,
    pub gop_header_seen: bool,
    pub last_gop_timecode: Option<u32>,
    pub prpa: u16,
}

impl Video {
    /// Create a decoder over a video elementary stream and parse the sequence
    /// header if present.
    pub fn new(video_es: Vec<u8>) -> Self {
        Self::new_with_fallback(video_es, 0, 0, 0.0, 1.0)
    }

    pub fn new_with_fallback(
        video_es: Vec<u8>,
        fallback_width: usize,
        fallback_height: usize,
        fallback_fps: f64,
        fallback_par: f64,
    ) -> Self {
        let mut s = Self {
            buffer: Buffer::new(video_es),
            framerate: 0.0,
            pixel_aspect_ratio: 0.0,
            time: 0.0,
            last_frame_time: 0.0,
            frames_decoded: 0,
            width: 0,
            height: 0,
            mb_width: 0,
            mb_height: 0,
            mb_size: 0,
            luma_width: 0,
            luma_height: 0,
            chroma_width: 0,
            chroma_height: 0,
            start_code: -1,
            temporal_reference: 0,
            picture_type: 0,
            motion_forward: Motion::default(),
            motion_backward: Motion::default(),
            has_sequence_header: false,
            quantizer_scale: 0,
            slice_begin: false,
            macroblock_address: 0,
            mb_row: 0,
            mb_col: 0,
            macroblock_type: 0,
            macroblock_intra: false,
            dc_predictor: [128; 3],
            frames: Vec::new(),
            cur: 0,
            fwd: 1,
            bwd: 2,
            block_data: [0; 64],
            intra_quant_matrix: [0; 64],
            non_intra_quant_matrix: [0; 64],
            has_reference_frame: false,
            has_fwd_reference: false,
            assume_no_b_frames: false,
            emitted_initial_ref: false,
            flush_single: false,
            fallback_width,
            fallback_height,
            fallback_fps,
            fallback_par,
            sequence_end_seen: false,
            sequence_header_seen: false,
            gop_header_seen: false,
            last_gop_timecode: None,
            prpa: 0x0023,
        };
        s.try_seek_initial_header();
        s
    }

    /// Returns true exactly once after an MPEG-1 sequence_end_code has been
    /// received, so the host can raise the end-of-sequence notification.
    pub fn take_sequence_end(&mut self) -> bool {
        std::mem::replace(&mut self.sequence_end_seen, false)
    }

    pub fn take_gop_seen(&mut self) -> bool {
        std::mem::replace(&mut self.gop_header_seen, false)
    }

    pub fn take_sequence_seen(&mut self) -> bool {
        std::mem::replace(&mut self.sequence_header_seen, false)
    }

    pub fn take_gop_timecode(&mut self) -> Option<u32> {
        self.last_gop_timecode.take()
    }

    pub fn is_buffer_empty(&self) -> bool {
        self.buffer.has_ended()
    }

    pub fn set_fallback_sequence(&mut self, width: usize, height: usize, framerate: f64, pixel_aspect_ratio: f64) {
        self.fallback_width = width;
        self.fallback_height = height;
        self.fallback_fps = framerate;
        self.fallback_par = pixel_aspect_ratio;
    }

    pub fn append(&mut self, data: &[u8]) {
        self.buffer.append(data);
        if !self.has_sequence_header {
            self.try_seek_initial_header();
        }
    }

    fn try_seek_initial_header(&mut self) -> bool {
        if self.has_sequence_header {
            return true;
        }
        let seq_off = self.buffer.start_code_offset(START_SEQUENCE as u8);
        let gop_off = self.buffer.start_code_offset(START_GOP as u8);
        let pic_off = self.buffer.start_code_offset(START_PICTURE as u8);
        if let Some(s) = seq_off {
            if gop_off.is_none_or(|g| s <= g) && pic_off.is_none_or(|p| s <= p) {
                if self.start_code != START_SEQUENCE {
                    self.start_code = self.buffer.find_start_code(START_SEQUENCE);
                }
                return self.start_code != -1 && self.decode_sequence_header();
            }
        }
        // Mid-GOP chapter seek fallback: only when sequence geometry was already learned on this disc
        // and a complete GOP header precedes the first picture ahead of any 0xB3 Sequence Header.
        if self.fallback_width > 0 && self.fallback_height > 0 {
            if let (Some(g), Some(p)) = (gop_off, pic_off) {
                if p > g && seq_off.is_none_or(|s| g < s) {
                    self.start_code = self.buffer.find_start_code(START_GOP);
                    self.apply_fallback_sequence_header();
                    return true;
                }
            }
        }
        if seq_off.is_some() {
            self.start_code = self.buffer.find_start_code(START_SEQUENCE);
            if self.start_code != -1 {
                return self.decode_sequence_header();
            }
        }
        false
    }

    pub fn has_header(&mut self) -> bool {
        self.try_seek_initial_header()
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn framerate(&self) -> f64 {
        self.framerate
    }
    pub fn pixel_aspect_ratio(&self) -> f64 {
        self.pixel_aspect_ratio
    }
    pub fn prpa(&self) -> u16 {
        if self.prpa != 0 { self.prpa } else { 0x0023 }
    }
    /// Display time (seconds) of the most recently returned frame.
    pub fn last_frame_time(&self) -> f64 {
        self.last_frame_time
    }
    /// Borrow a decoded frame by index (as returned by [`decode`](Self::decode)).
    pub fn frame(&self, index: usize) -> &Frame {
        &self.frames[index]
    }

    /// Decode the next frame in display order. Returns the index of the frame
    /// to display, or `None` if no more frames are available.
    pub fn decode(&mut self) -> Option<usize> {
        self.decode_with_flush(false)
    }

    pub fn decode_with_flush(&mut self, flush: bool) -> Option<usize> {
        if !self.has_sequence_header {
            self.try_seek_initial_header();
        }
        if !self.has_header() {
            return None;
        }
        loop {
            while self.start_code != START_PICTURE && self.start_code != -1 {
                if self.start_code == START_SEQUENCE {
                    if !self.buffer.has(64) {
                        return None;
                    }
                    if self.sequence_size_changes() && self.has_reference_frame && !self.assume_no_b_frames {
                        // Show the held reference picture before the new size drops it.
                        self.has_reference_frame = false;
                        self.has_fwd_reference = false;
                        return Some(self.emit(self.bwd));
                    }
                    if !self.decode_sequence_header() && self.start_code == START_SEQUENCE {
                        return None;
                    }
                } else if self.start_code == START_GOP {
                    if !self.buffer.has(27) {
                        return None;
                    }
                    self.gop_header_seen = true;
                    self.decode_gop_header();
                } else if self.start_code == START_SEQUENCE_END {
                    // Flush the final held reference picture before signaling 0xB7 sequence end.
                    if self.has_reference_frame
                        && !self.emitted_initial_ref
                        && !self.assume_no_b_frames
                    {
                        self.has_reference_frame = false;
                        self.has_fwd_reference = false;
                        return Some(self.emit(self.bwd));
                    }
                    self.sequence_end_seen = true;
                }
                self.start_code = self.buffer.next_start_code();
            }
            if self.start_code == -1 {
                self.start_code = self.buffer.next_start_code();
                if self.start_code != -1 {
                    continue;
                }
                // Flush the last reference frame at end of stream.
                if self.has_reference_frame
                    && !self.emitted_initial_ref
                    && !self.assume_no_b_frames
                    && (self.buffer.has_ended() || self.sequence_end_seen)
                {
                    self.has_reference_frame = false;
                    self.has_fwd_reference = false;
                    return Some(self.emit(self.bwd));
                }
                return None;
            }

            // Need a full picture buffered before decoding it (unless flushing a single frame).
            let allow_flush = flush || self.flush_single;
            if self.buffer.has_start_code(START_PICTURE) == -1
                && self.buffer.has_start_code(START_GOP) == -1
                && self.buffer.has_start_code(START_SEQUENCE) == -1
                && self.buffer.has_start_code(START_SEQUENCE_END) == -1
                && !self.buffer.has_ended()
                && !allow_flush
            {
                return None;
            }
            // Wait until at least the first macroblock slice of a flushed I-frame has arrived
            // before decoding mid-stream, unless the stream has ended cleanly.
            if allow_flush
                && self.buffer.has_start_code(START_PICTURE) == -1
                && self.buffer.has_start_code(START_GOP) == -1
                && self.buffer.has_start_code(START_SEQUENCE) == -1
                && self.buffer.has_start_code(START_SEQUENCE_END) == -1
                && !self.buffer.has_ended()
                && self.buffer.has_start_code(0x01) == -1
            {
                return None;
            }

            if !self.decode_picture() {
                continue;
            }

            let frame = if self.assume_no_b_frames {
                Some(self.bwd)
            } else if self.picture_type == PICTURE_TYPE_B {
                // Leading B-frames in an open GOP reference the previous GOP's forward picture,
                // which is blank right after a stream reset; emit the clean I-frame on flush
                // or suppress until a second reference frame populates `fwd`.
                if !self.has_fwd_reference {
                    if allow_flush && self.has_reference_frame && !self.emitted_initial_ref {
                        self.emitted_initial_ref = true;
                        Some(self.bwd)
                    } else {
                        None
                    }
                } else {
                    Some(self.cur)
                }
            } else if self.has_reference_frame {
                self.has_fwd_reference = true;
                if self.emitted_initial_ref {
                    self.emitted_initial_ref = false;
                    None
                } else {
                    Some(self.fwd)
                }
            } else {
                self.has_reference_frame = true;
                if allow_flush {
                    self.emitted_initial_ref = true;
                    Some(self.bwd)
                } else {
                    None
                }
            };

            if let Some(idx) = frame {
                return Some(self.emit(idx));
            }
        }
    }

    fn emit(&mut self, idx: usize) -> usize {
        self.last_frame_time = self.time;
        self.frames_decoded += 1;
        self.time = self.frames_decoded as f64 / self.framerate;
        self.buffer.discard_read_bytes();
        idx
    }

    // Peeks the size fields of a sequence header at the read position.
    fn sequence_size_changes(&mut self) -> bool {
        let pos = self.buffer.tell();
        let (w, h) = (self.buffer.read(12) as usize, self.buffer.read(12) as usize);
        self.buffer.seek(pos);
        w != 0 && h != 0 && (w != self.width || h != self.height)
    }

    fn decode_gop_header(&mut self) {
        if self.buffer.has(27) {
            let _drop_frame = self.buffer.read(1);
            let hours = self.buffer.read(5);
            let minutes = self.buffer.read(6);
            let _marker = self.buffer.read(1);
            let seconds = self.buffer.read(6);
            let pictures = self.buffer.read(6);
            let _closed_gop = self.buffer.read(1);
            let _broken_link = self.buffer.read(1);
            let sec_pic = ((seconds & 0x3F) << 6) | (pictures & 0x3F);
            let hr_min = ((hours & 0x1F) << 6) | (minutes & 0x3F);
            self.last_gop_timecode = Some((hr_min << 16) | sec_pic);
        }
    }

    fn decode_sequence_header(&mut self) -> bool {
        let saved_bit_index = self.buffer.bit_index;
        if !self.buffer.has(64) {
            return false;
        }

        let width = self.buffer.read(12) as usize;
        let height = self.buffer.read(12) as usize;
        if width == 0 || height == 0 {
            self.start_code = -1;
            return false;
        }
        self.width = width;
        self.height = height;

        let raw_par = self.buffer.read(4);
        let mut par_code = raw_par as i32 - 1;
        if par_code < 0 {
            par_code = 0;
        }
        let par_last = (PIXEL_ASPECT_RATIO.len() - 1) as i32;
        if par_code > par_last {
            par_code = par_last;
        }
        self.pixel_aspect_ratio = PIXEL_ASPECT_RATIO[par_code as usize];

        let raw_rate = self.buffer.read(4);
        self.framerate = PICTURE_RATE[raw_rate as usize];
        let prpa_val = ((raw_par as u16) << 4) | (raw_rate as u16);
        self.prpa = if prpa_val != 0 { prpa_val } else { 0x0023 };

        // Skip bit_rate, marker, buffer_size and constrained bit.
        self.buffer.skip(18 + 1 + 10 + 1);

        // Custom intra quant matrix?
        if self.buffer.read(1) != 0 {
            if !self.buffer.has(64 * 8 + 1) {
                self.buffer.bit_index = saved_bit_index;
                self.start_code = START_SEQUENCE;
                return false;
            }
            for i in 0..64 {
                let idx = ZIG_ZAG[i];
                self.intra_quant_matrix[idx] = self.buffer.read(8) as u8;
            }
        } else {
            self.intra_quant_matrix = INTRA_QUANT_MATRIX;
        }

        // Custom non-intra quant matrix?
        if self.buffer.read(1) != 0 {
            if !self.buffer.has(64 * 8) {
                self.buffer.bit_index = saved_bit_index;
                self.start_code = START_SEQUENCE;
                return false;
            }
            for i in 0..64 {
                let idx = ZIG_ZAG[i];
                self.non_intra_quant_matrix[idx] = self.buffer.read(8) as u8;
            }
        } else {
            self.non_intra_quant_matrix = NON_INTRA_QUANT_MATRIX;
        }

        // Header handled; a repeat of the same size keeps the reference pictures.
        self.start_code = -1;
        self.sequence_header_seen = true;
        if self.has_sequence_header && self.frames.first().map_or(false, |f| f.width == self.width && f.height == self.height) {
            return true;
        }
        self.init_sequence_buffers();
        true
    }

    fn apply_fallback_sequence_header(&mut self) {
        self.width = self.fallback_width;
        self.height = self.fallback_height;
        self.framerate = if self.fallback_fps > 0.0 { self.fallback_fps } else { 25.0 };
        self.pixel_aspect_ratio = if self.fallback_par > 0.0 { self.fallback_par } else { 1.0 };
        self.intra_quant_matrix = INTRA_QUANT_MATRIX;
        self.non_intra_quant_matrix = NON_INTRA_QUANT_MATRIX;
        self.sequence_header_seen = true;
        self.init_sequence_buffers();
    }

    fn init_sequence_buffers(&mut self) {
        self.has_reference_frame = false;
        self.has_fwd_reference = false;
        self.emitted_initial_ref = false;
        self.mb_width = (self.width + 15) >> 4;
        self.mb_height = (self.height + 15) >> 4;
        self.mb_size = self.mb_width * self.mb_height;
        self.luma_width = self.mb_width << 4;
        self.luma_height = self.mb_height << 4;
        self.chroma_width = self.mb_width << 3;
        self.chroma_height = self.mb_height << 3;

        self.frames = vec![self.make_frame(), self.make_frame(), self.make_frame()];
        self.cur = 0;
        self.fwd = 1;
        self.bwd = 2;

        self.has_sequence_header = true;
    }

    fn make_frame(&self) -> Frame {
        let luma = self.luma_width * self.luma_height;
        let chroma = self.chroma_width * self.chroma_height;
        Frame {
            width: self.width,
            height: self.height,
            temporal_reference: 0,
            picture_type: 0,
            y: Plane {
                width: self.luma_width,
                height: self.luma_height,
                data: vec![0; luma],
            },
            cr: Plane {
                width: self.chroma_width,
                height: self.chroma_height,
                data: vec![128; chroma],
            },
            cb: Plane {
                width: self.chroma_width,
                height: self.chroma_height,
                data: vec![128; chroma],
            },
        }
    }
}

impl Video {
    fn skip_picture_slices(&mut self) {
        loop {
            self.start_code = self.buffer.next_start_code();
            if self.start_code != START_EXTENSION
                && self.start_code != START_USER_DATA
                && !is_slice_start_code(self.start_code)
            {
                break;
            }
        }
    }

    fn decode_picture(&mut self) -> bool {
        let temporal_reference = self.buffer.read(10) as u16;
        self.picture_type = self.buffer.read(3) as i32;
        self.buffer.skip(16); // vbv_delay

        // D frames or unknown coding type.
        if self.picture_type <= 0 || self.picture_type > PICTURE_TYPE_B {
            self.skip_picture_slices();
            return false;
        }

        if self.picture_type == PICTURE_TYPE_PREDICTIVE || self.picture_type == PICTURE_TYPE_B {
            self.motion_forward.full_px = self.buffer.read(1) != 0;
            let f_code = self.buffer.read(3) as i32;
            if f_code == 0 {
                self.skip_picture_slices();
                return false;
            }
            self.motion_forward.r_size = f_code - 1;
        }

        if self.picture_type == PICTURE_TYPE_B {
            self.motion_backward.full_px = self.buffer.read(1) != 0;
            let f_code = self.buffer.read(3) as i32;
            if f_code == 0 {
                self.skip_picture_slices();
                return false;
            }
            self.motion_backward.r_size = f_code - 1;
        }

        if !self.has_reference_frame && !self.assume_no_b_frames && self.picture_type != PICTURE_TYPE_INTRA {
            self.skip_picture_slices();
            return false;
        }

        self.temporal_reference = temporal_reference;
        self.frames[self.cur].temporal_reference = temporal_reference;
        self.frames[self.cur].picture_type = self.picture_type as u8;

        let frame_temp = self.fwd;
        if self.picture_type == PICTURE_TYPE_INTRA || self.picture_type == PICTURE_TYPE_PREDICTIVE {
            self.fwd = self.bwd;
        }

        // Find first slice start code; skip extension and user data.
        loop {
            self.start_code = self.buffer.next_start_code();
            if self.start_code != START_EXTENSION && self.start_code != START_USER_DATA {
                break;
            }
        }

        while is_slice_start_code(self.start_code) {
            // A damaged or cut off slice must not read into the next start code.
            let end = self.buffer.next_start_code_bit();
            self.decode_slice(self.start_code & 0xFF, end);
            self.buffer.bit_index = self.buffer.bit_index.min(end);
            if self.macroblock_address >= self.mb_size as i32 - 1 {
                break;
            }
            self.start_code = self.buffer.next_start_code();
        }

        // Rotate prediction frames for reference pictures.
        if self.picture_type == PICTURE_TYPE_INTRA || self.picture_type == PICTURE_TYPE_PREDICTIVE {
            self.bwd = self.cur;
            self.cur = frame_temp;
        }
        true
    }

    fn decode_slice(&mut self, slice: i32, end: usize) {
        self.slice_begin = true;
        self.macroblock_address = (slice - 1) * self.mb_width as i32 - 1;

        self.motion_forward.h = 0;
        self.motion_forward.v = 0;
        self.motion_backward.h = 0;
        self.motion_backward.v = 0;
        self.dc_predictor = [128; 3];

        self.quantizer_scale = self.buffer.read(5) as i32;

        // Skip extra slice information.
        while self.buffer.read(1) != 0 {
            self.buffer.skip(8);
        }

        loop {
            self.decode_macroblock();
            if self.macroblock_address >= self.mb_size as i32 - 1
                || self.buffer.bit_index >= end
                || !self.buffer.peek_non_zero(23)
            {
                break;
            }
        }
    }

    fn decode_macroblock(&mut self) {
        // Decode address increment.
        let mut increment = 0i32;
        let mut t = self.buffer.read_vlc(MACROBLOCK_ADDRESS_INCREMENT) as i32;
        while t == 34 {
            // macroblock_stuffing
            t = self.buffer.read_vlc(MACROBLOCK_ADDRESS_INCREMENT) as i32;
        }
        while t == 35 {
            // macroblock_escape
            increment += 33;
            t = self.buffer.read_vlc(MACROBLOCK_ADDRESS_INCREMENT) as i32;
        }
        increment += t;

        if self.slice_begin {
            self.slice_begin = false;
            self.macroblock_address += increment;
        } else {
            if self.macroblock_address + increment >= self.mb_size as i32 {
                return; // invalid
            }
            if increment > 1 {
                self.dc_predictor = [128; 3];
                if self.picture_type == PICTURE_TYPE_PREDICTIVE {
                    self.motion_forward.h = 0;
                    self.motion_forward.v = 0;
                }
            }
            while increment > 1 {
                self.macroblock_address += 1;
                self.mb_row = (self.macroblock_address as usize) / self.mb_width;
                self.mb_col = (self.macroblock_address as usize) % self.mb_width;
                self.predict_macroblock();
                increment -= 1;
            }
            self.macroblock_address += 1;
        }

        if self.macroblock_address < 0 {
            return;
        }
        self.mb_row = (self.macroblock_address as usize) / self.mb_width;
        self.mb_col = (self.macroblock_address as usize) % self.mb_width;
        if self.mb_col >= self.mb_width || self.mb_row >= self.mb_height {
            return; // corrupt stream
        }

        let table = macroblock_type_table(self.picture_type);
        self.macroblock_type = self.buffer.read_vlc(table) as i32;
        self.macroblock_intra = (self.macroblock_type & 0x01) != 0;
        self.motion_forward.is_set = (self.macroblock_type & 0x08) != 0;
        self.motion_backward.is_set = (self.macroblock_type & 0x04) != 0;

        if (self.macroblock_type & 0x10) != 0 {
            self.quantizer_scale = self.buffer.read(5) as i32;
        }

        if self.macroblock_intra {
            self.motion_forward.h = 0;

self.motion_forward.v = 0;
            self.motion_backward.h = 0;
            self.motion_backward.v = 0;
        } else {
            self.dc_predictor = [128; 3];
            self.decode_motion_vectors();
            self.predict_macroblock();
        }

        let cbp = if (self.macroblock_type & 0x02) != 0 {
            self.buffer.read_vlc(CODE_BLOCK_PATTERN) as i32
        } else if self.macroblock_intra {
            0x3f
        } else {
            0
        };

        let mut mask = 0x20;
        for block in 0..6 {
            if (cbp & mask) != 0 {
                self.decode_block(block);
            }
            mask >>= 1;
        }
    }

    fn decode_motion_vectors(&mut self) {
        if self.motion_forward.is_set {
            let r_size = self.motion_forward.r_size;
            self.motion_forward.h = self.decode_motion_vector(r_size, self.motion_forward.h);
            self.motion_forward.v = self.decode_motion_vector(r_size, self.motion_forward.v);
        } else if self.picture_type == PICTURE_TYPE_PREDICTIVE {
            self.motion_forward.h = 0;
            self.motion_forward.v = 0;
        }

        if self.motion_backward.is_set {
            let r_size = self.motion_backward.r_size;
            self.motion_backward.h = self.decode_motion_vector(r_size, self.motion_backward.h);
            self.motion_backward.v = self.decode_motion_vector(r_size, self.motion_backward.v);
        }
    }

    fn decode_motion_vector(&mut self, r_size: i32, mut motion: i32) -> i32 {
        let fscale = 1 << r_size;
        let m_code = self.buffer.read_vlc(MOTION) as i32;
        let d = if m_code != 0 && fscale != 1 {
            let r = self.buffer.read(r_size as usize) as i32;
            let mut dd = ((m_code.abs() - 1) << r_size) + r + 1;
            if m_code < 0 {
                dd = -dd;
            }
            dd
        } else {
            m_code
        };

        motion += d;
        if motion > (fscale << 4) - 1 {
            motion -= fscale << 5;
        } else if motion < -(fscale << 4) {
            motion += fscale << 5;
        }
        motion
    }

    fn predict_macroblock(&mut self) {
        let mut fw_h = self.motion_forward.h;
        let mut fw_v = self.motion_forward.v;
        if self.motion_forward.full_px {
            fw_h <<= 1;
            fw_v <<= 1;
        }

        if self.picture_type == PICTURE_TYPE_B {
            let mut bw_h = self.motion_backward.h;
            let mut bw_v = self.motion_backward.v;
            if self.motion_backward.full_px {
                bw_h <<= 1;
                bw_v <<= 1;
            }

            if self.motion_forward.is_set {
                self.copy_or_interpolate_macroblock(self.fwd, fw_h, fw_v, false);
                if self.motion_backward.is_set {
                    self.copy_or_interpolate_macroblock(self.bwd, bw_h, bw_v, true);
                }
            } else {
                self.copy_or_interpolate_macroblock(self.bwd, bw_h, bw_v, false);
            }
        } else {
            self.copy_or_interpolate_macroblock(self.fwd, fw_h, fw_v, false);
        }
    }

    fn copy_or_interpolate_macroblock(
        &mut self,
        src_idx: usize,
        mh: i32,
        mv: i32,
        interpolate: bool,
    ) {
        let (mb_row, mb_col, mbw, mbh) = (self.mb_row, self.mb_col, self.mb_width, self.mb_height);
        let cur = self.cur;
        let (dst, src) = frame_pair(&mut self.frames, cur, src_idx);
        process_macroblock(
            &src.y.data,
            &mut dst.y.data,
            mb_row,
            mb_col,
            mbw,
            mbh,
            mh,
            mv,
            16,
            interpolate,
        );
        process_macroblock(
            &src.cr.data,
            &mut dst.cr.data,
            mb_row,
            mb_col,
            mbw,
            mbh,
            mh / 2,
            mv / 2,
            8,
            interpolate,
        );
        process_macroblock(
            &src.cb.data,
            &mut dst.cb.data,
            mb_row,
            mb_col,
            mbw,
            mbh,
            mh / 2,
            mv / 2,
            8,
            interpolate,
        );
    }

    fn decode_block(&mut self, block: i32) {
        let mut n = 0usize;
        let intra = self.macroblock_intra;

        if intra {
            // DC coefficient prediction.
            let plane_index = if block > 3 { (block - 3) as usize } else { 0 };

let predictor = self.dc_predictor[plane_index];
            let dct_size = self.buffer.read_vlc(dct_size_table(plane_index)) as i32;

            if dct_size > 0 {
                let differential = self.buffer.read(dct_size as usize) as i32;
                if (differential & (1 << (dct_size - 1))) != 0 {
                    self.block_data[0] = predictor + differential;
                } else {
                    self.block_data[0] = predictor + (-(1 << dct_size) | (differential + 1));
                }
            } else {
                self.block_data[0] = predictor;
            }

            self.dc_predictor[plane_index] = self.block_data[0];
            self.block_data[0] *= 8;
            n = 1;
        }

        let quant_matrix = if intra {
            self.intra_quant_matrix
        } else {
            self.non_intra_quant_matrix
        };

        // AC coefficients (+DC for non-intra).
        loop {
            let coeff = self.buffer.read_vlc_uint(DCT_COEFF);

            if coeff == 0x0001 && n > 0 && self.buffer.read(1) == 0 {
                break; // end_of_block
            }

            let run: i32;
            let mut level: i32;
            if coeff == 0xffff {
                // escape
                run = self.buffer.read(6) as i32;
                level = self.buffer.read(8) as i32;
                if level == 0 {
                    level = self.buffer.read(8) as i32;
                } else if level == 128 {
                    level = self.buffer.read(8) as i32 - 256;
                } else if level > 128 {
                    level -= 256;
                }
            } else {
                run = (coeff >> 8) as i32;
                level = (coeff & 0xff) as i32;
                if self.buffer.read(1) != 0 {
                    level = -level;
                }
            }

            n += run as usize;
            if n >= 64 {
                self.block_data = [0; 64];
                return; // invalid
            }

            let de_zig_zagged = ZIG_ZAG[n];
            n += 1;

            let level = dequantize(level, intra, self.quantizer_scale, quant_matrix[de_zig_zagged]);

            self.block_data[de_zig_zagged] = level;
        }

        // Move the block into its plane.
        let mut s = self.block_data;
        self.block_data = [0; 64];
        let n_is_one = n == 1;
        if !n_is_one {
            idct(&mut s);
        }

        let (dw, di) = if block < 4 {
            let mut di = (self.mb_row * self.luma_width + self.mb_col) << 4;
            if (block & 1) != 0 {
                di += 8;
            }
            if (block & 2) != 0 {
                di += self.luma_width << 3;
            }
            (self.luma_width, di)
        } else {
            let di = ((self.mb_row * self.luma_width) << 2) + (self.mb_col << 3);
            (self.chroma_width, di)
        };

        let cur = self.cur;
        let frame = &mut self.frames[cur];
        let d = if block < 4 {
            &mut frame.y.data
        } else if block == 4 {
            &mut frame.cb.data
        } else {
            &mut frame.cr.data
        };

        if intra {
            if n_is_one {
                let value = clamp_u8((s[0] + 4) >> 3);
                block_set_const(d, di, dw, value);
            } else {
                block_set_overwrite(d, di, dw, &s);
            }
        } else if n_is_one {
            let value = (s[0] + 4) >> 3;
            block_set_add_const(d, di, dw, value);
        } else {
            block_set_add(d, di, dw, &s);
        }
    }
}

/// Split out two distinct frames from the slice: a mutable destination and an
/// immutable source. `dst` must not equal `src`.
fn frame_pair(frames: &mut [Frame], dst: usize, src: usize) -> (&mut Frame, &Frame) {
    debug_assert_ne!(dst, src);
    if dst < src {
        let (a, b) = frames.split_at_mut(src);
        (&mut a[dst], &b[0])
    } else {
        let (a, b) = frames.split_at_mut(dst);
        (&mut b[0], &a[src])
    }
}

// 8x8 block writers (block source width is 8).
fn block_set_const(d: &mut [u8], mut di: usize, dw: usize, val: u8) {
    let dest_scan = dw - 8;

for _y in 0..8 {
        for _x in 0..8 {
            d[di] = val;
            di += 1;
        }
        di += dest_scan;
    }
}

fn block_set_overwrite(d: &mut [u8], mut di: usize, dw: usize, s: &[i32; 64]) {
    let dest_scan = dw - 8;
    let mut si = 0;
    for _y in 0..8 {
        for _x in 0..8 {
            d[di] = clamp_u8(s[si]);
            si += 1;
            di += 1;
        }
        di += dest_scan;
    }
}

fn block_set_add_const(d: &mut [u8], mut di: usize, dw: usize, value: i32) {
    let dest_scan = dw - 8;
    for _y in 0..8 {
        for _x in 0..8 {
            d[di] = clamp_u8(d[di] as i32 + value);
            di += 1;
        }
        di += dest_scan;
    }
}

fn block_set_add(d: &mut [u8], mut di: usize, dw: usize, s: &[i32; 64]) {
    let dest_scan = dw - 8;
    let mut si = 0;
    for _y in 0..8 {
        for _x in 0..8 {
            d[di] = clamp_u8(d[di] as i32 + s[si]);
            si += 1;
            di += 1;
        }
        di += dest_scan;
    }
}

fn process_macroblock(
    s: &[u8],
    d: &mut [u8],
    mb_row: usize,
    mb_col: usize,
    mb_width: usize,
    _mb_height: usize,
    motion_h: i32,
    motion_v: i32,
    block_size: usize,
    interpolate: bool,
) {
    let dw = mb_width * block_size;
    let hp = motion_h >> 1;
    let vp = motion_v >> 1;
    let odd_h = (motion_h & 1) != 0;
    let odd_v = (motion_v & 1) != 0;

    let si0 = ((mb_row * block_size) as i64 + vp as i64) * dw as i64
        + (mb_col * block_size) as i64
        + hp as i64;
    let di0 = ((mb_row * dw + mb_col) * block_size) as i64;
    // Half-pel neighbours are clamped below, so only the full-pel block must fit.
    let needed_si_max = si0 + ((block_size - 1) * dw + block_size - 1) as i64;
    let needed_di_max = di0 + ((block_size - 1) * dw + block_size) as i64;
    if si0 < 0 || needed_si_max >= s.len() as i64 || di0 < 0 || needed_di_max > d.len() as i64 {
        return; // corrupt video
    }

    let mut si = si0 as usize;
    let mut di = di0 as usize;
    let scan = dw - block_size;
    let rows = s.len() / dw;
    for _y in 0..block_size {
        for _x in 0..block_size {
            // Half-pel neighbours past the picture edge repeat the edge sample.
            let below = if si / dw + 1 < rows { dw } else { 0 };
            let right = usize::from(si % dw + 1 < dw);
            let (s01, s10, s11) = (si + right, si + below, si + below + right);
            let val: i32 = match (interpolate, odd_h, odd_v) {
                (false, false, false) => s[si] as i32,
                (false, false, true) => (s[si] as i32 + s[s10] as i32 + 1) >> 1,
                (false, true, false) => (s[si] as i32 + s[s01] as i32 + 1) >> 1,
                (false, true, true) => {
                    (s[si] as i32
                        + s[s01] as i32
                        + s[s10] as i32
                        + s[s11] as i32
                        + 2)
                        >> 2
                }
                (true, false, false) => (d[di] as i32 + s[si] as i32 + 1) >> 1,
                (true, false, true) => {
                    (d[di] as i32 + ((s[si] as i32 + s[s10] as i32 + 1) >> 1) + 1) >> 1
                }
                (true, true, false) => {
                    (d[di] as i32 + ((s[si] as i32 + s[s01] as i32 + 1) >> 1) + 1) >> 1
                }
                (true, true, true) => {
                    (d[di] as i32
                        + ((s[si] as i32
                            + s[s01] as i32
                            + s[s10] as i32
                            + s[s11] as i32
                            + 2)
                            >> 2)
                        + 1)
                        >> 1
                }
            };
            d[di] = val as u8;
            si += 1;
            di += 1;
        }
        si += scan;
        di += scan;
    }
}

/// Dequantize, oddify, clip. The division cuts toward zero for both signs and a zero stays zero.
fn dequantize(level: i32, intra: bool, scale: i32, weight: u8) -> i32 {
    let mut level = level * 2;
    if !intra {
        level += level.signum();
    }
    level = level * scale * i32::from(weight) / 16;
    if level & 1 == 0 {
        level -= level.signum();
    }
    level.clamp(-2048, 2047)
}

/// One pass of the transform over eight rows of eight columns.
fn idct_pass(b: &mut [[f32; 8]; 8]) {
    for i in 0..8 {
        let b1 = b[4][i];
        let b3 = b[2][i] + b[6][i];
        let b4 = b[5][i] - b[3][i];
        let tmp1 = b[1][i] + b[7][i];
        let tmp2 = b[3][i] + b[5][i];
        let b6 = b[1][i] - b[7][i];
        let b7 = tmp1 + tmp2;
        let m0 = b[0][i];
        let x4 = b6 * 1.847_759_1 - b4 * 0.765_366_85 - b7;
        let x0 = x4 - (tmp1 - tmp2) * std::f32::consts::SQRT_2;
        let x1 = m0 - b1;
        let x2 = (b[2][i] - b[6][i]) * std::f32::consts::SQRT_2 - b3;
        let x3 = m0 + b1;
        let y3 = x1 + x2;
        let y4 = x3 + b3;
        let y5 = x1 - x2;
        let y6 = x3 - b3;
        let y7 = -x0 - (b4 * 1.847_759_1 + b6 * 0.765_366_85);
        b[0][i] = b7 + y4;
        b[1][i] = x4 + y3;
        b[2][i] = y5 - x0;
        b[3][i] = y6 - y7;
        b[4][i] = y6 + y7;
        b[5][i] = x0 + y5;
        b[6][i] = y3 - x4;
        b[7][i] = y4 - b7;
    }
}

fn idct(block: &mut [i32; 64]) {
    let mut a = [[0.0f32; 8]; 8];
    for i in 0..64 {
        a[i / 8][i % 8] = block[i] as f32 * PREMULTIPLIER_MATRIX[i];
    }
    idct_pass(&mut a);
    let mut t = [[0.0f32; 8]; 8];
    for y in 0..8 {
        for x in 0..8 {
            t[x][y] = a[y][x];
        }
    }
    idct_pass(&mut t);
    // With 1.5 * 2^23 added, the low bits of the float are the value rounded to the nearest integer.
    for y in 0..8 {
        for x in 0..8 {
            block[y * 8 + x] = (t[x][y] + 12_582_912.0).to_bits() as i32 - 0x4B40_0000;
        }
    }
}

impl Frame {
    /// Convert this YCrCb frame to XRGB8888 and write it into `dst`, scaling
    /// (nearest-neighbour) to `dst_w` x `dst_h`. `dst` must hold dst_w*dst_h u32.
    /// Uses the BT.601 conversion (same coefficients as PL_MPEG).
    pub fn write_rgb_scaled(&self, dst: &mut [u32], dst_w: usize, dst_h: usize) {
        if dst_w == 0 || dst_h == 0 {
            return;
        }
        let sw = self.width.max(1);
        let sh = self.height.max(1);
        let yw = self.y.width;
        let cw = self.cr.width;
        let studio = crate::mcd212::studio_levels();

        for ty in 0..dst_h {
            let sy = (ty * sh / dst_h).min(sh - 1);
            let y_row = sy * yw;
            let c_row = (sy / 2) * cw;
            let d_row = ty * dst_w;
            for tx in 0..dst_w {
                let sx = (tx * sw / dst_w).min(sw - 1);
                let yv = self.y.data[y_row + sx] as i32;
                let ci = c_row + (sx / 2);
                let cr = self.cr.data[ci] as i32 - 128;
                let cb = self.cb.data[ci] as i32 - 128;

                let (yy, r, g, b) = if studio {
                    // Studio level: luma keeps its pedestal, chroma is scaled by 219/255.
                    (yv, (cr * 89827 + 32768) >> 16, (cb * 22049 + cr * 45758 + 32768) >> 16, (cb * 113538 + 32768) >> 16)
                } else {
                    (((yv - 16) * 76309) >> 16, (cr * 104597) >> 16, (cb * 25674 + cr * 53278) >> 16, (cb * 132201) >> 16)
                };

                let rr = clamp_u8(yy + r) as u32;
                let gg = clamp_u8(yy - g) as u32;
                let bb = clamp_u8(yy + b) as u32;
                dst[d_row + tx] = 0xFF00_0000 | (rr << 16) | (gg << 8) | bb;
            }
        }
    }
}


#[cfg(test)]
mod edge_mc_tests {
    use super::{process_macroblock, Video};

    fn sequence_header(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0, 0, 1, 0xB3, (w >> 4) as u8, ((w & 15) << 4 | h >> 8) as u8, h as u8, 0x13];
        v.extend([0xFF, 0xFF, 0xE0, 0x00]);
        v.extend(std::iter::repeat(0).take(160));
        v
    }

    #[test]
    fn new_sequence_header_resizes_the_decoder() {
        let mut es = sequence_header(32, 16);
        es.extend(sequence_header(48, 16));
        es.extend([0, 0, 1, 0x00, 0x00, 0x08, 0xFF, 0xF8]);
        es.extend([0, 0, 1, 0x00, 0x00, 0x48, 0xFF, 0xF8]);
        es.extend(std::iter::repeat(0).take(16));
        let mut v = Video::new(es);
        assert_eq!(v.width(), 32);
        assert!(v.take_sequence_seen() && !v.take_sequence_seen());
        v.decode();
        assert_eq!((v.width(), v.frame(0).y.width), (48, 48));
        assert!(v.take_sequence_seen());
    }

    fn gop_header() -> [u8; 8] {
        [0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00]
    }

    fn picture_and_slice_with_tref(tref: u16, pic_type: u8) -> Vec<u8> {
        let b0 = ((tref >> 2) & 0xFF) as u8;
        let b1 = (((tref & 0x03) as u8) << 6) | ((pic_type & 0x07) << 3);
        vec![
            0, 0, 1, 0x00, b0, b1, 0xFF, 0xF8, 0x90, 0x00,
            0, 0, 1, 0x01, 0x08, 0x00, 0x00, 0x00,
        ]
    }

    fn picture_and_slice(pic_type: u8) -> Vec<u8> {
        picture_and_slice_with_tref(0, pic_type)
    }

    #[test]
    fn midstream_gop_without_sequence_header_uses_fallback_and_emits_once() {
        let mut es = Vec::new();
        es.extend(gop_header());
        es.extend(picture_and_slice(1)); // I-frame without leading 0xB3
        let mut v = Video::new_with_fallback(es, 16, 16, 25.0, 1.0);
        assert_eq!((v.width(), v.height()), (16, 16));
        assert!(v.decode_with_flush(false).is_none());
        assert!(v.decode_with_flush(true).is_some());
        assert!(v.emitted_initial_ref);
        // Subsequent P-frame must not re-emit the already-flushed initial I-frame.
        v.append(&picture_and_slice(2));
        v.append(&[0, 0, 1, 0x00, 0x00, 0x10]); // Starts next picture without reaching EOF.
        assert!(v.decode_with_flush(false).is_none());
        assert!(!v.emitted_initial_ref);
    }

    #[test]
    fn leading_b_frame_before_second_reference_is_suppressed() {
        let mut es = sequence_header(16, 16);
        es.extend(gop_header());
        es.extend(picture_and_slice(1)); // I-frame (fwd ref still blank)
        es.extend(picture_and_slice(3)); // Open-GOP leading B-frame
        es.extend(picture_and_slice(2)); // P-frame
        es.extend(gop_header()); // Terminates the P-frame
        let mut v = Video::new(es);
        // Suppressed B-frame is skipped; P-frame rotates `fwd` and emits the clean I-frame.
        assert!(v.decode_with_flush(false).is_some());
        assert!(v.has_fwd_reference);
    }

    #[test]
    fn real_sequence_header_not_bypassed_by_fallback_when_picture_present() {
        let mut es = sequence_header(48, 32);
        es.extend(gop_header());
        es.extend(picture_and_slice(1));
        let v = Video::new_with_fallback(es, 352, 288, 25.0, 1.0);
        assert_eq!((v.width(), v.height()), (48, 32));
    }

    #[test]
    fn orphan_p_and_b_frames_before_first_intra_are_skipped() {
        let mut es = sequence_header(16, 16);
        es.extend(picture_and_slice(2)); // Orphan P-frame without reference
        es.extend(picture_and_slice(3)); // Orphan B-frame without reference
        es.extend(gop_header());
        let mut v = Video::new(es);
        assert!(v.decode_with_flush(false).is_none());
        assert!(!v.has_reference_frame);

        let mut intra = picture_and_slice(1); // First valid I-frame
        intra.extend(gop_header());
        v.append(&intra);
        assert!(v.decode_with_flush(true).is_some());
        assert!(v.has_reference_frame);
    }

    #[test]
    fn half_pel_at_bottom_right_edge_repeats_edge_sample() {
        // 2x2 macroblocks of 16x16 luma; vector points to the last block with +1/2 pel both ways.
        let dw = 32;
        let s: Vec<u8> = (0..dw * dw).map(|i| (i % 251) as u8).collect();
        let mut d = vec![0u8; dw * dw];
        process_macroblock(&s, &mut d, 1, 1, 2, 2, 1, 1, 16, false);
        let last = dw * dw - 1;
        assert_eq!(d[last], s[last]);
    }

    #[test]
    fn sequence_end_defers_until_all_preceding_pictures_and_ref_frame_flush() {
        // I-frame, P-frame, then 0xB7 buffered all at once: sequence_end must wait until both emit.
        let mut es = sequence_header(16, 16);
        es.extend(gop_header());
        es.extend(picture_and_slice(1));
        es.extend(picture_and_slice(2));
        es.extend([0, 0, 1, 0xB7]);

        let mut v = Video::new(es);
        assert!(!v.take_sequence_end(), "0xB7 in input buffer must not signal end eagerly");

        assert!(v.decode_with_flush(false).is_some(), "I-frame should emit first");
        assert!(!v.take_sequence_end(), "0xB7 must not fire before final P-frame flushes");

        assert!(v.decode_with_flush(false).is_some(), "trailing P-frame should flush before 0xB7");
        assert!(!v.take_sequence_end(), "0xB7 must not fire on the same call that emits P-frame");

        assert!(v.decode_with_flush(false).is_none());
        assert!(v.take_sequence_end(), "0xB7 must signal only once all frames have decoded");
    }

    #[test]
    fn sequence_end_after_trailing_b_frame_flushes_final_reference_picture() {
        let mut es = sequence_header(16, 16);
        es.extend(gop_header());
        es.extend(picture_and_slice(1));
        es.extend(picture_and_slice(2));
        es.extend(picture_and_slice(3));
        es.extend([0, 0, 1, 0xB7]);

        let mut v = Video::new(es);
        let mut decoded = 0usize;
        while let Some(_) = v.decode() {
            decoded += 1;
            assert!(
                !v.take_sequence_end(),
                "0xB7 must not fire before all 3 frames (including final P reference after trailing B) emit"
            );
        }
        assert_eq!(decoded, 3, "I, trailing B, and held P reference must all emit");
        assert!(v.take_sequence_end(), "0xB7 must fire once all 3 frames have been returned");
    }

    #[test]
    fn picture_metadata_follows_b_frame_reordering() {
        let mut es = sequence_header(16, 16);
        es.extend(gop_header());
        es.extend(picture_and_slice_with_tref(2, 1)); // I (tref=2)
        es.extend(picture_and_slice_with_tref(5, 2)); // P (tref=5)
        es.extend(picture_and_slice_with_tref(3, 3)); // B (tref=3)
        es.extend(picture_and_slice_with_tref(4, 3)); // B (tref=4)
        es.extend(picture_and_slice_with_tref(8, 2)); // P (tref=8)
        es.extend([0, 0, 1, 0xB7]);

        let mut v = Video::new(es);
        let mut meta = Vec::new();
        while let Some(idx) = v.decode() {
            let f = v.frame(idx);
            meta.push((f.temporal_reference, f.picture_type));
        }
        assert_eq!(meta, vec![(2, 1), (3, 3), (4, 3), (5, 2), (8, 2)]);
    }
}

#[cfg(test)]
mod accuracy_tests {
    use super::{dequantize, idct, Video};

    #[test]
    fn dequantize_cuts_toward_zero_for_both_signs() {
        assert_eq!(dequantize(1, true, 3, 22), 7); // 132 / 16 = 8, made odd
        assert_eq!(dequantize(-1, true, 3, 22), -7);
        assert_eq!(dequantize(1, true, 1, 4), 0);
        assert_eq!(dequantize(-1, true, 1, 4), 0);
        assert_eq!(dequantize(2, false, 4, 16), 19);
        assert_eq!(dequantize(-2, false, 4, 16), -19);
        assert_eq!(dequantize(255, true, 31, 83), 2047);
        assert_eq!(dequantize(-255, true, 31, 83), -2048);
    }

    // Accuracy limits of IEEE 1180 against the transform computed in double precision.
    #[test]
    fn idct_matches_the_exact_transform() {
        let c: Vec<Vec<f64>> = (0..8)
            .map(|u| {
                let k = if u == 0 { 0.125f64.sqrt() } else { 0.5 };
                (0..8).map(|x| k * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()).collect()
            })
            .collect();
        let mut seed = 1u32;
        let (mut square, mut sum, blocks) = (0.0f64, 0.0f64, 500);
        for n in 0..blocks {
            let limit = [5, 256, 300][n % 3];
            let pixels: Vec<f64> = (0..64)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    f64::from((seed >> 16) as i32 % (2 * limit + 1) - limit)
                })
                .collect();
            let mut coeff = [0i32; 64];
            for i in 0..64 {
                let v: f64 = (0..64).map(|p| pixels[p] * c[i / 8][p / 8] * c[i % 8][p % 8]).sum();
                coeff[i] = (v.round() as i32).clamp(-2048, 2047);
            }
            let mut ours = coeff;
            idct(&mut ours);
            for p in 0..64 {
                let exact: f64 = (0..64).map(|i| f64::from(coeff[i]) * c[i / 8][p / 8] * c[i % 8][p % 8]).sum();
                let e = f64::from(ours[p]) - exact.round();
                assert!(e.abs() <= 1.0);
                square += e * e;
                sum += e;
            }
        }
        let n = (blocks * 64) as f64;
        assert!(square / n <= 0.02 && (sum / n).abs() <= 0.0015, "{} {}", square / n, sum / n);
    }

    fn bytes(bits: &str) -> Vec<u8> {
        bits.as_bytes().chunks(8).map(|b| (0..8).fold(0, |v, i| v << 1 | u8::from(b.get(i) == Some(&b'1')))).collect()
    }

    // A 32x32 intra picture, its first luma block 31 steps brighter than the one before.
    fn intra_picture(macroblocks: usize, tail: &str) -> Vec<u8> {
        let first = "11".to_owned() + "1110" + "11111" + "10" + &"10010".repeat(3) + &"0010".repeat(2);
        let mut v = vec![0, 0, 1, 0x00, 0x00, 0x08, 0xFF, 0xF8, 0, 0, 1, 0x01];
        v.extend(bytes(&("010000".to_owned() + &first.repeat(macroblocks) + tail)));
        v
    }

    #[test]
    fn cut_off_slice_leaves_the_next_picture_whole() {
        let mut head = vec![0, 0, 1, 0xB3, 2, 0, 32, 0x13, 0xFF, 0xFF, 0xE0, 0x00];
        let gop = [0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00];
        head.extend(gop);
        let mut clean = head.clone();
        clean.extend(intra_picture(4, ""));
        clean.extend([0, 0, 1, 0xB7]);
        let mut cut = head;
        cut.extend(intra_picture(1, "1111101111110000001")); // ends inside an escape code
        cut.extend(gop);
        cut.extend(intra_picture(4, ""));
        cut.extend([0, 0, 1, 0xB7]);

        let last = |es: Vec<u8>| {
            let mut v = Video::new(es);
            let mut shown = Vec::new();
            while let Some(i) = v.decode() {
                shown.push(v.frame(i).y.data.clone());
            }
            (shown.len(), shown.pop().unwrap())
        };
        let (one, whole) = last(clean);
        let (two, after_cut) = last(cut);
        assert_eq!((one, two), (1, 2));
        assert!(whole[0] > 128 && whole == after_cut);
    }
}

// Savestate: the decoder is created on demand, so a state may need one before loading into it.
impl Default for Video {
    fn default() -> Self {
        Video::new(Vec::new())
    }
}

opencdi::impl_state!(Plane { width, height, data } skip {});
opencdi::impl_state!(Frame { width, height, temporal_reference, picture_type, y, cr, cb } skip {});
opencdi::impl_state!(Motion { full_px, is_set, r_size, h, v } skip {});

opencdi::impl_state!(Video {
    buffer, framerate, pixel_aspect_ratio, time, last_frame_time, frames_decoded,
    width, height, mb_width, mb_height, mb_size, luma_width, luma_height, chroma_width, chroma_height,
    start_code, temporal_reference, picture_type, motion_forward, motion_backward, has_sequence_header,
    quantizer_scale, slice_begin, macroblock_address, mb_row, mb_col, macroblock_type, macroblock_intra,
    dc_predictor, frames, cur, fwd, bwd, block_data, intra_quant_matrix, non_intra_quant_matrix,
    has_reference_frame, has_fwd_reference, assume_no_b_frames, emitted_initial_ref, flush_single,
    fallback_width, fallback_height, fallback_fps, fallback_par,
    sequence_end_seen, sequence_header_seen,
    gop_header_seen, last_gop_timecode, prpa,
} skip {});
