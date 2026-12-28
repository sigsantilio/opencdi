// Minimal 68000 emitter for the stub ROM: only the instructions the generator needs.
#[derive(Default)]
pub struct Asm {
    pub base: u32,
    pub out: Vec<u8>,
}

impl Asm {
    pub fn new(base: u32) -> Self {
        Self { base, out: Vec::new() }
    }
    pub fn pc(&self) -> u32 {
        self.base + self.out.len() as u32
    }
    pub fn word(&mut self, w: u16) {
        self.out.extend_from_slice(&w.to_be_bytes());
    }
    pub fn long(&mut self, l: u32) {
        self.out.extend_from_slice(&l.to_be_bytes());
    }
    pub fn move_sr_imm(&mut self, sr: u16) {
        self.word(0x46FC);
        self.word(sr);
    }
    pub fn stop(&mut self, sr: u16) {
        self.word(0x4E72);
        self.word(sr);
    }
    pub fn rte(&mut self) {
        self.word(0x4E73);
    }
    pub fn trap(&mut self, n: u8) {
        self.word(0x4E40 | (n as u16 & 15));
    }
    // lea abs.l,An
    pub fn lea_abs(&mut self, an: u8, addr: u32) {
        self.word(0x41F9 | ((an as u16) << 9));
        self.long(addr);
    }
    // move.w #imm,Dn
    pub fn move_w_imm_dn(&mut self, dn: u8, imm: u16) {
        self.word(0x303C | ((dn as u16) << 9));
        self.word(imm);
    }
    // move.l (A0)+,(A1)+
    pub fn move_l_a0pi_a1pi(&mut self) {
        self.word(0x22D8);
    }
    // dbra Dn,target (target is an absolute address)
    pub fn dbra(&mut self, dn: u8, target: u32) {
        let at = self.pc() + 2;
        self.word(0x51C8 | dn as u16);
        self.word((target.wrapping_sub(at)) as u16);
    }
    // bra.s to an absolute address within +-126 bytes
    pub fn bra_s(&mut self, target: u32) {
        let at = self.pc() + 2;
        let d = target as i64 - at as i64;
        assert!((-128..=127).contains(&d) && d != 0, "bra.s out of range");
        self.word(0x6000 | (d as u8 as u16));
    }
    // bra.s to self
    pub fn spin(&mut self) -> u32 {
        let here = self.pc();
        self.word(0x60FE);
        here
    }
}
