//! A two-player link session over the ported lockstep drivers.
//!
//! The session owns player 2 and borrows player 1 from the application each step. Both machines
//! share one coordinator ([`sio_drivers::GbaLockstepCoordinator`]) or one [`GbLockstep`], and
//! the runner only advances an awake player. That is the single-threaded equivalent of the Qt
//! frontend's `mCoreThreadWaitFromThread`/`mCoreThreadStopWaiting` handoff: a player that the
//! driver put to sleep is skipped until its peer's event wakes it.

use std::sync::{Arc, Mutex};

use eframe::egui;
use gb_machine::{GbLinkSync, GbLockstep};
use sio_drivers::GbaLockstepCoordinator;

use crate::emulator::{Emulator, PlatformKind};

/// Guard against a machine that never reaches a frame while the peer keeps waking it.
const MAX_LINK_LOOPS: u32 = 200_000;

/// Which driver pair drives the session.
enum LinkKind {
    /// `src/gba/sio/lockstep.c`.
    Gba {
        coordinator: Arc<Mutex<GbaLockstepCoordinator>>,
    },
    /// `src/gb/sio/lockstep.c`.
    Gb { lockstep: GbLockstep },
}

/// One running two-player session.
pub struct LinkSession {
    /// The second machine; the first is the application's current emulator.
    pub player2: Emulator,
    kind: LinkKind,
    connected: bool,
    frames: u64,
    status: String,
}

fn pixel_color(pixel: u32) -> egui::Color32 {
    egui::Color32::from_rgb(
        (pixel & 0xFF) as u8,
        ((pixel >> 8) & 0xFF) as u8,
        ((pixel >> 16) & 0xFF) as u8,
    )
}

/// The fixed player-2 keyboard map: I/J/K/L for the d-pad, U/O for A/B, P for Start and Y for
/// Select. None of these collide with the default SDL-style player-1 bindings.
#[must_use]
pub fn player2_keys(ctx: &egui::Context) -> u32 {
    const MAP: [(egui::Key, u32); 8] = [
        (egui::Key::U, 0),
        (egui::Key::O, 1),
        (egui::Key::Y, 2),
        (egui::Key::P, 3),
        (egui::Key::L, 4),
        (egui::Key::J, 5),
        (egui::Key::I, 6),
        (egui::Key::K, 7),
    ];
    ctx.input(|input| {
        let mut keys = 0;
        for (key, bit) in MAP {
            if input.key_down(key) {
                keys |= 1 << bit;
            }
        }
        keys
    })
}

impl LinkSession {
    /// Attaches both machines to a fresh lockstep pair.
    ///
    /// `player1` stays owned by the caller; `player2` is moved into the session.
    pub fn new(player1: &mut Emulator, mut player2: Emulator) -> Result<Self, String> {
        if player1.kind() != player2.kind() {
            return Err("link players must run on the same platform".to_owned());
        }
        match player1 {
            Emulator::Gba(first) => {
                let Emulator::Gba(second) = &mut player2 else {
                    return Err("link players must run on the same platform".to_owned());
                };
                #[allow(clippy::arc_with_non_send_sync)]
                let coordinator = Arc::new(Mutex::new(GbaLockstepCoordinator::new()));
                if !first.core.attach_lockstep(&coordinator, Some(0)) {
                    return Err("player 1 already has a serial driver".to_owned());
                }
                if !second.core.attach_lockstep(&coordinator, Some(1)) {
                    return Err("player 2 already has a serial driver".to_owned());
                }
                Ok(Self {
                    player2,
                    kind: LinkKind::Gba { coordinator },
                    connected: true,
                    frames: 0,
                    status: String::new(),
                })
            }
            Emulator::Gb(first) => {
                let Emulator::Gb(second) = &mut player2 else {
                    return Err("link players must run on the same platform".to_owned());
                };
                let lockstep = GbLockstep::new();
                let sync = GbLinkSync::new();
                if !first.core.attach_lockstep(&lockstep, sync.clone()) {
                    return Err("player 1 already has a serial driver".to_owned());
                }
                if !second.core.attach_lockstep(&lockstep, sync.clone()) {
                    return Err("player 2 already has a serial driver".to_owned());
                }
                Ok(Self {
                    player2,
                    kind: LinkKind::Gb { lockstep },
                    connected: true,
                    frames: 0,
                    status: String::new(),
                })
            }
        }
    }

    /// Which platform the link is running.
    #[must_use]
    pub fn platform(&self) -> PlatformKind {
        self.player2.kind()
    }

    /// Whether both lockstep players are still attached.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.connected
    }

    /// A short connection/state line for the status bar and the second view.
    #[must_use]
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Runs both machines until each has produced one frame, honouring their sleep state.
    pub fn step(&mut self, player1: &mut Emulator, keys1: u32, keys2: u32) {
        player1.set_keys(keys1);
        self.player2.set_keys(keys2);
        let before1 = player1.frame_counter();
        let before2 = self.player2.frame_counter();
        let mut loops = 0;
        let mut waiting = false;

        match (&mut self.kind, &mut *player1, &mut self.player2) {
            (LinkKind::Gba { .. }, Emulator::Gba(first), Emulator::Gba(second)) => {
                while (first.frame_counter() == before1 || second.frame_counter() == before2)
                    && loops < MAX_LINK_LOOPS
                {
                    loops += 1;
                    let asleep1 = first.core.link_asleep();
                    let asleep2 = second.core.link_asleep();
                    if asleep1 && asleep2 {
                        waiting = true;
                        break;
                    }
                    if !asleep1 {
                        first.core.run_loop();
                    }
                    if !asleep2 {
                        second.core.run_loop();
                    }
                }
            }
            (LinkKind::Gb { .. }, Emulator::Gb(first), Emulator::Gb(second)) => {
                while (first.frame_counter() == before1 || second.frame_counter() == before2)
                    && loops < MAX_LINK_LOOPS
                {
                    loops += 1;
                    let asleep1 = first.core.link_asleep();
                    let asleep2 = second.core.link_asleep();
                    if asleep1 && asleep2 {
                        waiting = true;
                        break;
                    }
                    if !asleep1 {
                        first.core.run_loop();
                    }
                    if !asleep2 {
                        second.core.run_loop();
                    }
                }
            }
            _ => {}
        }

        if player1.frame_counter() != before1 {
            self.frames = self.frames.wrapping_add(1);
        }
        player1.drain_audio();
        self.player2.drain_audio();

        self.connected = match &self.kind {
            LinkKind::Gba { coordinator } => {
                coordinator
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .attached()
                    >= 2
            }
            LinkKind::Gb { lockstep, .. } => lockstep.attached() >= 2,
        };
        self.status = if waiting {
            format!("{}P link: waiting for the peer", self.platform().label())
        } else if self.connected {
            format!(
                "{}P link: connected ({} frames)",
                self.platform().label(),
                self.frames
            )
        } else {
            format!("{}P link: peer detached", self.platform().label())
        };
    }

    /// Detaches both machines and leaves them running as single-player cores.
    pub fn stop(&mut self, player1: &mut Emulator) {
        match (&self.kind, player1, &mut self.player2) {
            (LinkKind::Gba { .. }, Emulator::Gba(first), Emulator::Gba(second)) => {
                first.core.detach_lockstep();
                second.core.detach_lockstep();
            }
            (LinkKind::Gb { .. }, Emulator::Gb(first), Emulator::Gb(second)) => {
                first.core.detach_lockstep();
                second.core.detach_lockstep();
            }
            _ => {}
        }
        self.connected = false;
        self.status = "link stopped".to_owned();
    }

    /// Copies player 2's framebuffer into an egui texture.
    pub fn update_texture(
        &self,
        ctx: &egui::Context,
        texture: &mut Option<egui::TextureHandle>,
    ) -> Option<(usize, usize)> {
        let (width, height) = self.player2.screen_size();
        if width == 0 || height == 0 {
            *texture = None;
            return None;
        }
        let mut pixels = vec![egui::Color32::BLACK; width * height];
        let mut copied = false;
        self.player2.with_pixels(|stride, source| {
            if source.len() < stride * height || stride < width {
                return;
            }
            for y in 0..height {
                let row = &source[y * stride..y * stride + width];
                for (target, &pixel) in pixels[y * width..(y + 1) * width].iter_mut().zip(row) {
                    *target = pixel_color(pixel);
                }
            }
            copied = true;
        });
        if !copied {
            return None;
        }
        let image = egui::ColorImage::new([width, height], pixels);
        match texture.as_mut() {
            Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
            None => {
                *texture = Some(ctx.load_texture(
                    "link-framebuffer",
                    image,
                    egui::TextureOptions::NEAREST,
                ));
            }
        }
        Some((width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal GBA image: `b .` at the entry point and an all-zero homebrew header.
    fn gba_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x200];
        rom[..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
        rom
    }

    /// A minimal DMG image: `jr -2` at the cartridge entry point.
    fn gb_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100] = 0x18;
        rom[0x101] = 0xFE;
        rom
    }

    #[test]
    fn gb_link_runs_both_machines() {
        let rom = gb_rom();
        let mut player1 = Emulator::from_rom_gui(rom.clone(), None, None).expect("player 1 ROM");
        let player2 = Emulator::from_rom_gui(rom, None, None).expect("player 2 ROM");
        let mut link = LinkSession::new(&mut player1, player2).expect("link attaches");
        let before = player1.frame_counter();
        for _ in 0..3 {
            link.step(&mut player1, 0, 0);
        }
        assert!(player1.frame_counter() > before, "player 1 did not advance");
        assert!(link.player2.frame_counter() > 0, "player 2 did not advance");
        link.stop(&mut player1);
        let before = player1.frame_counter();
        player1.run_frame();
        assert!(
            player1.frame_counter() > before,
            "player 1 stalled after detach"
        );
    }

    #[test]
    fn gba_link_runs_both_machines() {
        let rom = gba_rom();
        let mut player1 = Emulator::from_rom_gui(rom.clone(), None, None).expect("player 1 ROM");
        let player2 = Emulator::from_rom_gui(rom, None, None).expect("player 2 ROM");
        let mut link = LinkSession::new(&mut player1, player2).expect("link attaches");
        let before = player1.frame_counter();
        for _ in 0..3 {
            link.step(&mut player1, 0, 0);
        }
        assert!(player1.frame_counter() > before, "player 1 did not advance");
        assert!(link.player2.frame_counter() > 0, "player 2 did not advance");
        link.stop(&mut player1);
        assert!(!link.connected());
        let before = player1.frame_counter();
        player1.run_frame();
        assert!(
            player1.frame_counter() > before,
            "player 1 stalled after detach"
        );
    }
}
