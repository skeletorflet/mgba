//! Regression for the e-Reader wiring in `gba-core`.
//!
//! The e-Reader is a cartridge override (`PEAJ`/`PSAJ`/`PSAE`): the override must raise
//! `HW_EREADER`, install the calibration pages in the save medium, and make the memory bus route
//! the register and flash windows to the ported device.

use gba_core::GbaSystem;
use gba_ereader::{HW_EREADER, STATE_SIZE};

#[test]
fn core_exposes_ereader_when_flagged() {
    let mut system = GbaSystem::new();
    assert_eq!(system.host().cart_hw.devices & HW_EREADER, 0);

    let mut over = gba_overrides::Override::new(*b"PEAJ");
    over.hardware = gba_overrides::HW_EREADER;
    over.save_type = gba_overrides::SaveType::Flash1m;
    gba_overrides::apply(system.host_mut(), &over);

    assert_ne!(system.host().cart_hw.devices & HW_EREADER, 0);
    assert_eq!(&system.host().save[0xD000..0xD003], b"Car");
    assert_eq!(&system.host().save[0xE000..0xE003], b"Car");

    let mut card = vec![0u8; 2912];
    for (index, byte) in card.iter_mut().enumerate() {
        *byte = index as u8;
    }
    assert!(system.queue_ereader_card(&card));
    assert!(system.host().ereader.dots.is_none());

    {
        let memory = system.memory_mut();
        memory.store16(0x0DF8_0000, 0x0005, None);
        assert_eq!(memory.load16(0x0DF8_0000, None), 5);
        memory.store8(0x0E00_FFB0, 0x10, None);
        assert_eq!(memory.load8(0x0E00_FFB0, None), 0x10);
        memory.store8(0x0E00_FFB1, 0x00, None);
    }

    // Starting the scan and clocking the scanline consumes the queued card.
    assert!(system.host().ereader.dots.is_some());
    assert_eq!(system.host().ereader.scan_x, -24);

    // The e-Reader snapshot is host-side because the C savestate omits the device.
    let mut state = [0u8; STATE_SIZE];
    assert!(system.save_ereader_state(&mut state));
    system.host_mut().ereader.reset();
    assert_eq!(system.host().ereader.register_control1, 0x80);
    assert!(system.load_ereader_state(&state));
    assert_eq!(system.host().ereader.scan_x, -24);
    assert_eq!(system.host().ereader.register_control0, state[0]);
}
