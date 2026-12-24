// Stub ROM image generated at run time: vector table, reset code, boot gate, idle loop.
use crate::asm::Asm;
use crate::layout::*;

// Gate trap numbers used by the stub's own code (user calls use TRAP #0).
pub const TRAP_BOOT: u8 = 2;
// Stub entries: a service stub forwards a call to the kernel's own routine, the return stub ends a guest routine the kernel started.
pub const TRAP_SVC: u8 = 3;
pub const TRAP_RET: u8 = 4;
pub const SVC_STRIDE: u32 = 8;

pub struct StubRom {
    pub image: Vec<u8>,
    pub reset_pc: u32,
    pub idle_pc: u32,
    pub fault_pc: u32,
    pub ret_pc: u32,
    pub svc_base: u32,
}

const TABLE_BYTES: u32 = (VECTOR_COUNT as u32) * 4;

pub fn build() -> StubRom {
    let reset_pc = ROM_BASE + TABLE_BYTES;
    let mut code = Asm::new(reset_pc);
    code.move_sr_imm(0x2700);
    code.lea_abs(0, ROM_BASE);
    code.lea_abs(1, PLANE_A);
    code.move_w_imm_dn(0, (VECTOR_COUNT - 1) as u16);
    let lp = code.pc();
    code.move_l_a0pi_a1pi();
    code.dbra(0, lp);
    code.trap(TRAP_BOOT);
    code.word(0);
    let idle_pc = code.pc();
    code.stop(0x2700);
    code.bra_s(idle_pc);
    let fault_pc = code.spin();
    let ret_pc = code.pc();
    code.trap(TRAP_RET);
    code.word(0);
    code.spin();
    while code.pc() % SVC_STRIDE != 0 {
        code.word(0);
    }
    let svc_base = code.pc();
    for call in 0..=crate::ext::CALL_DRV_GET {
        code.trap(TRAP_SVC);
        code.word(call);
        code.word(0x4E75);
        code.word(0);
    }
    let mut table = Asm::new(ROM_BASE);
    table.long(SSP_INIT);
    table.long(reset_pc);
    for _ in 2..VECTOR_COUNT {
        table.long(fault_pc);
    }
    let mut image = table.out;
    image.extend_from_slice(&code.out);
    image.resize(ROM_SIZE, 0);
    StubRom { image, reset_pc, idle_pc, fault_pc, ret_pc, svc_base }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testhost::TestHost;

    #[test]
    fn reset_copies_vectors_and_reaches_boot_gate() {
        let rom = build();
        let mut h = TestHost::new();
        h.install_rom(&rom.image);
        h.reset();
        assert_eq!(h.cpu.pc, rom.reset_pc);
        assert_eq!(h.run_to_trap(200), Some(TRAP_BOOT));
        for v in 2..VECTOR_COUNT {
            let at = v * 4;
            assert_eq!(u32::from_be_bytes(h.bus.a[at..at + 4].try_into().unwrap()), rom.fault_pc, "vector {v}");
        }
        assert_eq!(u32::from_be_bytes(h.bus.a[4..8].try_into().unwrap()), rom.reset_pc);
    }

    #[test]
    fn image_has_no_rom_dependency_and_fits() {
        let rom = build();
        assert_eq!(rom.image.len(), ROM_SIZE);
        assert!(rom.idle_pc > rom.reset_pc && rom.fault_pc > rom.idle_pc);
    }
}
