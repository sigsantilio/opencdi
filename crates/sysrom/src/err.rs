// OS-9 error numbers (OS-9 Technical Manual error table).
pub const E_PTHFUL: u16 = 0xC8;
pub const E_BPNUM: u16 = 0xC9;
pub const E_MEMFUL: u16 = 0xCF;
pub const E_UNKSVC: u16 = 0xD0;
pub const E_EOF: u16 = 0xD3;
pub const E_PNNF: u16 = 0xD8;
pub const E_CEF: u16 = 0xDA;
pub const E_FULL: u16 = 0xDB;
pub const E_MNF: u16 = 0xDD;
pub const E_BMID: u16 = 0xDE;
pub const E_BMCRC: u16 = 0xE0;
pub const E_KWNMOD: u16 = 0xE7;
// no memory of the colour asked for
pub const E_NORAM: u16 = 0xED;
pub const E_NOCHLD: u16 = 0xD9;
pub const E_IDLL: u16 = 0xFA;
pub const E_ILLPRM: u16 = 0xCA;
pub const E_ILLARG: u16 = 0xCB;
pub const E_EVNTID: u16 = 0xA7;
pub const E_EVNF: u16 = 0xA8;
pub const E_EVBUSY: u16 = 0xA9;
// observed (fmvdemo on both boards): a line table id that was never given out
pub const E_UNID: u16 = 0x0604;
pub const E_IDFULL: u16 = 0xB8;
// observed (590 display table calls in the logs of both boards): a row, entry or count outside the table
pub const E_DCPRM: u16 = 0x0600;
pub const E_ABORT: u16 = 0x060A;
// A second path claiming the video device is refused with this error.
pub const E_VIDOWNED: u16 = 0xE7;
pub const E_READ: u16 = 0xF4;
pub const E_WRITE: u16 = 0xF5;
pub const E_SHARE: u16 = 0xFD;
pub const E_NOTRDY: u16 = 0x00F6;
