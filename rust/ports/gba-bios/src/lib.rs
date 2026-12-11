#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA BIOS software-interrupt layer (`src/gba/bios.c`).
//!
//! `bios.c` is the HLE half of the GBA BIOS: when no real BIOS image is loaded it implements the
//! SWIs that are cheap in C (division, square root, arc tangent, affine matrix setup, BIOS
//! checksum, MIDI frequency, bit unpacking and the LZ77/Huffman/RLE/delta decompressors), and
//! forwards the rest (soft reset, halt, IntrWait/VBlankIntrWait, Stop, CpuSet/CpuFastSet and the
//! sound-driver calls) to the ARM SWI vector so the small HLE BIOS blob can run them; those
//! handlers only validate their arguments and raise the exception, exactly as `bios.c` does. This
//! crate mirrors that split. Everything outside the SWI layer lives behind the [`Gba`] trait: the ARM
//! register file (including banked registers), memory loads/stores by width with their cycle
//! counters, the video/audio buffers, the SWI vector and timing counters.
//!
//! The decompressors assume the signature bytes of the GBA compression formats and reproduce the
//! original's quirks exactly: unaligned halfword destinations, the LZ77 overrun path (including
//! the VBA-compat early exit), the Huffman symbol size fallback, RLE padding, and the register
//! values left behind on every return path.

/// The source of a memory access, matching `enum mMemoryAccessSource`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum AccessSource {
    #[default]
    Unknown = 0,
    Program = 1,
    Dma = 2,
    System = 3,
    Decompress = 4,
    Copy = 5,
}

/// Log levels, matching `enum mLogLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LogLevel {
    Fatal = 0x01,
    Error = 0x02,
    Warn = 0x04,
    Info = 0x08,
    Debug = 0x10,
    Stub = 0x20,
    GameError = 0x40,
}

/// Execution state of the ARM core, matching `enum ExecutionMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum ExecutionMode {
    Arm = 0,
    Thumb = 1,
}

/// The emulator core interface the SWI layer talks to.
///
/// Methods mirror the fields and calls of `struct GBA` / `struct ARMCore` that `bios.c` uses.
/// Memory access methods take an optional cycle counter, matching the `int* cycleCounter`
/// argument of the ARM memory callbacks; only the LZ77 decompressor passes one.
#[allow(clippy::too_many_arguments)]
pub trait Gba {
    /// Reads a general-purpose register (`cpu->gprs`).
    fn gpr(&self, index: usize) -> u32;
    /// Writes a general-purpose register (`cpu->gprs`).
    fn set_gpr(&mut self, index: usize, value: u32);

    /// The packed CPSR (`cpu->cpsr.packed`).
    fn cpsr(&self) -> u32;
    /// Replaces the packed CPSR.
    fn set_cpsr(&mut self, value: u32);
    /// The packed SPSR (`cpu->spsr.packed`).
    fn spsr(&self) -> u32;
    /// Replaces the packed SPSR.
    fn set_spsr(&mut self, value: u32);

    /// The current instruction set (`cpu->executionMode`).
    fn execution_mode(&self) -> ExecutionMode;
    /// Adds to the CPU cycle counter (`cpu->cycles`).
    fn add_cycles(&mut self, cycles: i32);

    /// `cpu->memory.activeNonseqCycles16`.
    fn active_nonseq_cycles16(&self) -> u32;
    /// `cpu->memory.activeNonseqCycles32`.
    fn active_nonseq_cycles32(&self) -> u32;
    /// `cpu->memory.activeSeqCycles16`.
    fn active_seq_cycles16(&self) -> u32;
    /// `cpu->memory.activeSeqCycles32`.
    fn active_seq_cycles32(&self) -> u32;

    /// Reads a byte.
    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// Reads a halfword, applying the ARM unaligned rotate.
    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// Reads a word, applying the ARM unaligned rotate.
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// Writes a byte.
    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>);
    /// Writes a halfword.
    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>);
    /// Writes a word.
    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>);

    /// The current memory access source.
    fn access_source(&self) -> AccessSource;
    /// Replaces the memory access source.
    fn set_access_source(&mut self, source: AccessSource);

    /// The active memory region (`gba->memory.activeRegion`, a 24-bit region number).
    fn active_region(&self) -> i32;
    /// Replaces the active memory region.
    fn set_active_region(&mut self, region: i32);

    /// Reads a 16-bit IO register by halfword index (`gba->memory.io[index]`).
    fn io16(&self, index: usize) -> u16;

    /// The 256 KiB of EWRAM.
    fn wram(&mut self) -> &mut [u8];
    /// The 32 KiB of IWRAM.
    fn iwram(&mut self) -> &mut [u8];
    /// The 1 KiB palette RAM.
    fn palette(&mut self) -> &mut [u8];
    /// The 96 KiB of VRAM.
    fn vram(&mut self) -> &mut [u8];
    /// The 1 KiB of OAM.
    fn oam(&mut self) -> &mut [u8];
    /// The PSG wave channel waveform (`audio.psg.ch3.wavedata32`).
    fn wavedata(&mut self) -> &mut [u8];

    /// Resets the video renderer (`renderer->reset`).
    fn video_reset(&mut self);
    /// Writes a video register through the renderer (`renderer->writeVideoRegister`).
    fn write_video_register(&mut self, address: u32, value: u16);

    /// The pending BIOS stall cycle count (`gba->biosStall`).
    fn bios_stall(&self) -> u32;
    /// Replaces the pending BIOS stall cycle count.
    fn set_bios_stall(&mut self, value: u32);
    /// Replaces the BIOS prefetch word (`gba->memory.biosPrefetch`).
    fn set_bios_prefetch(&mut self, value: u32);

    /// Whether a real BIOS image is loaded (`gba->memory.fullBios`).
    fn full_bios(&self) -> bool;
    /// Whether the VBA-compatible LZ77 overrun behavior is enabled (`gba->vbaBugCompat`).
    fn vba_bug_compat(&self) -> bool;

    /// Emits a log message.
    fn log(&mut self, level: LogLevel, message: std::fmt::Arguments<'_>);

    /// Raises the ARM SWI exception (`ARMRaiseSWI`).
    fn raise_swi(&mut self);
    /// Enters the GBA STOP state (`GBAStop`).
    fn stop(&mut self);
    /// Flushes the AGB print buffer (`GBAPrintFlush`).
    fn print_flush(&mut self);

    /// Switches the ARM banked-register set (`ARMSetPrivilegeMode`).
    fn set_privilege_mode(&mut self, mode: u8);
    /// Reloads execution state from CPSR (`_ARMReadCPSR`).
    ///
    /// The GBA core performs its delayed IRQ test here (`GBATestIRQNoDelay`), so a host that
    /// models interrupts implements the check in this hook.
    fn read_cpsr(&mut self);
    /// Loads the prefetch pipeline from the current PC (`ARMWritePC`).
    fn write_pc(&mut self);

    /// `GBAStoreMultiple` with `LSM_DB`, used by the simulated BIOS SWI entry.
    fn store_multiple_db(&mut self, address: u32, mask: u16) -> u32;
}

// SWI numbers from `enum GBASwi`.
pub const GBA_SWI_SOFT_RESET: i32 = 0x00;
pub const GBA_SWI_REGISTER_RAM_RESET: i32 = 0x01;
pub const GBA_SWI_HALT: i32 = 0x02;
pub const GBA_SWI_STOP: i32 = 0x03;
pub const GBA_SWI_INTR_WAIT: i32 = 0x04;
pub const GBA_SWI_VBLANK_INTR_WAIT: i32 = 0x05;
pub const GBA_SWI_DIV: i32 = 0x06;
pub const GBA_SWI_DIV_ARM: i32 = 0x07;
pub const GBA_SWI_SQRT: i32 = 0x08;
pub const GBA_SWI_ARCTAN: i32 = 0x09;
pub const GBA_SWI_ARCTAN2: i32 = 0x0A;
pub const GBA_SWI_CPU_SET: i32 = 0x0B;
pub const GBA_SWI_CPU_FAST_SET: i32 = 0x0C;
pub const GBA_SWI_GET_BIOS_CHECKSUM: i32 = 0x0D;
pub const GBA_SWI_BG_AFFINE_SET: i32 = 0x0E;
pub const GBA_SWI_OBJ_AFFINE_SET: i32 = 0x0F;
pub const GBA_SWI_BIT_UNPACK: i32 = 0x10;
pub const GBA_SWI_LZ77_UNCOMP_WRAM: i32 = 0x11;
pub const GBA_SWI_LZ77_UNCOMP_VRAM: i32 = 0x12;
pub const GBA_SWI_HUFFMAN_UNCOMP: i32 = 0x13;
pub const GBA_SWI_RL_UNCOMP_WRAM: i32 = 0x14;
pub const GBA_SWI_RL_UNCOMP_VRAM: i32 = 0x15;
pub const GBA_SWI_DIFF_8BIT_UNFILTER_WRAM: i32 = 0x16;
pub const GBA_SWI_DIFF_8BIT_UNFILTER_VRAM: i32 = 0x17;
pub const GBA_SWI_DIFF_16BIT_UNFILTER: i32 = 0x18;
pub const GBA_SWI_SOUND_BIAS: i32 = 0x19;
pub const GBA_SWI_SOUND_DRIVER_INIT: i32 = 0x1A;
pub const GBA_SWI_SOUND_DRIVER_MODE: i32 = 0x1B;
pub const GBA_SWI_SOUND_DRIVER_MAIN: i32 = 0x1C;
pub const GBA_SWI_SOUND_DRIVER_VSYNC: i32 = 0x1D;
pub const GBA_SWI_SOUND_CHANNEL_CLEAR: i32 = 0x1E;
pub const GBA_SWI_MIDI_KEY_2_FREQ: i32 = 0x1F;
pub const GBA_SWI_MUSIC_PLAYER_OPEN: i32 = 0x20;
pub const GBA_SWI_MUSIC_PLAYER_START: i32 = 0x21;
pub const GBA_SWI_MUSIC_PLAYER_STOP: i32 = 0x22;
pub const GBA_SWI_MUSIC_PLAYER_CONTINUE: i32 = 0x23;
pub const GBA_SWI_MUSIC_PLAYER_FADE_OUT: i32 = 0x24;
pub const GBA_SWI_MULTI_BOOT: i32 = 0x25;
pub const GBA_SWI_HARD_RESET: i32 = 0x26;
pub const GBA_SWI_CUSTOM_HALT: i32 = 0x27;
pub const GBA_SWI_SOUND_DRIVER_VSYNC_OFF: i32 = 0x28;
pub const GBA_SWI_SOUND_DRIVER_VSYNC_ON: i32 = 0x29;
pub const GBA_SWI_SOUND_DRIVER_GET_JUMP_LIST: i32 = 0x2A;
pub const GBA_SWI_BUG_JUMP_TO_EWRAM: i32 = 0xD4;

/// The expected BIOS checksum (`GBA_BIOS_CHECKSUM`).
pub const GBA_BIOS_CHECKSUM: u32 = 0xBAAE_187F;
/// Size of the BIOS in bytes.
pub const GBA_SIZE_BIOS: u32 = 0x4000;
/// Size of EWRAM in bytes.
pub const GBA_SIZE_EWRAM: usize = 0x40000;
/// Size of IWRAM in bytes.
pub const GBA_SIZE_IWRAM: usize = 0x8000;

const GBA_BASE_EWRAM: u32 = 0x0200_0000;
const GBA_BASE_IO: u32 = 0x0400_0000;
const GBA_REGION_EWRAM: u32 = 0x2;
const BASE_OFFSET: u32 = 24;

// IO register offsets used by the reset routine (`enum GBAIORegisters`).
const GBA_REG_DISPCNT: u32 = 0x000;
const GBA_REG_BG0CNT: u32 = 0x008;
const GBA_REG_SOUND1CNT_LO: u32 = 0x060;
const GBA_REG_SOUNDBIAS: u32 = 0x088;
const GBA_REG_SIOCNT: u32 = 0x128;
const GBA_REG_SIOMLT_SEND: u32 = 0x12A;
const GBA_REG_RCNT: u32 = 0x134;
const GBA_REG_JOYCNT: u32 = 0x140;
const GBA_REG_JOY_RECV_LO: u32 = 0x150;
const GBA_REG_JOY_TRANS_LO: u32 = 0x154;
const RCNT_INITIAL: u16 = 0x8000;

const MODE_SYSTEM: u8 = 0x1F;

/// Software-interrupt dispatcher mirroring `GBASwi16` and the file-local helpers.
///
/// The type carries no state; every effect goes through the [`Gba`] host, exactly like the C
/// implementation works on `struct GBA`. The single `Bios` value exists so callers can treat the
/// SWI layer as a unit in the same shape as the other ported GBA components.
#[derive(Clone, Copy, Debug)]
pub struct Bios;

impl Default for Bios {
    fn default() -> Self {
        Self::new()
    }
}

impl Bios {
    /// Creates the SWI dispatcher.
    pub const fn new() -> Self {
        Self
    }

    /// Handles a 16-bit SWI (`GBASwi16`).
    pub fn swi16<G: Gba + ?Sized>(&mut self, gba: &mut G, immediate: i32) {
        gba.log(
            LogLevel::Debug,
            format_args!(
                "SWI: {immediate:02X} r0: {:08X} r1: {:08X} r2: {:08X} r3: {:08X}",
                gba.gpr(0),
                gba.gpr(1),
                gba.gpr(2),
                gba.gpr(3)
            ),
        );

        match immediate {
            0xF0 => {
                // Used for internal stall counting.
                gba.set_gpr(11, gba.bios_stall());
                return;
            }
            0xFA => {
                gba.print_flush();
                return;
            }
            _ => {}
        }

        if gba.full_bios() {
            gba.raise_swi();
            return;
        }

        let mut use_stall = false;
        match immediate {
            GBA_SWI_SOFT_RESET => gba.raise_swi(),
            GBA_SWI_REGISTER_RAM_RESET => register_ram_reset(gba),
            GBA_SWI_HALT => {
                gba.raise_swi();
                return;
            }
            GBA_SWI_STOP => gba.stop(),
            GBA_SWI_VBLANK_INTR_WAIT | GBA_SWI_INTR_WAIT => {
                gba.raise_swi();
                return;
            }
            GBA_SWI_DIV => {
                use_stall = true;
                div(gba, gba.gpr(0) as i32, gba.gpr(1) as i32);
            }
            GBA_SWI_DIV_ARM => {
                use_stall = true;
                div(gba, gba.gpr(1) as i32, gba.gpr(0) as i32);
            }
            GBA_SWI_SQRT => {
                use_stall = true;
                let mut cycles = 0u32;
                let root = sqrt(gba.gpr(0), &mut cycles);
                gba.set_gpr(0, root as u32);
                gba.set_bios_stall(cycles);
            }
            GBA_SWI_ARCTAN => {
                use_stall = true;
                let mut r1 = 0i32;
                let mut r3 = 0i32;
                let mut cycles = 0u32;
                let value = arc_tan(gba.gpr(0) as i32, Some(&mut r1), Some(&mut r3), &mut cycles);
                gba.set_gpr(0, value as i32 as u32);
                gba.set_gpr(1, r1 as u32);
                gba.set_gpr(3, r3 as u32);
                gba.set_bios_stall(cycles);
            }
            GBA_SWI_ARCTAN2 => {
                use_stall = true;
                let mut r1 = gba.gpr(1) as i32;
                let mut cycles = 0u32;
                let value = arc_tan2(
                    gba.gpr(0) as i32,
                    gba.gpr(1) as i32,
                    Some(&mut r1),
                    &mut cycles,
                );
                gba.set_gpr(0, (value as u16) as u32);
                gba.set_gpr(1, r1 as u32);
                gba.set_gpr(3, 0x170);
                gba.set_bios_stall(cycles);
            }
            GBA_SWI_CPU_SET | GBA_SWI_CPU_FAST_SET => {
                if (gba.gpr(0) as i32) >> BASE_OFFSET < GBA_REGION_EWRAM as i32 {
                    gba.log(LogLevel::GameError, format_args!("Cannot CpuSet from BIOS"));
                    // Fall through to the standard SWI timing below.
                } else {
                    let align = if gba.gpr(2) & (1 << 26) != 0 { 3 } else { 1 };
                    if gba.gpr(0) & align != 0 {
                        gba.log(
                            LogLevel::GameError,
                            format_args!("Misaligned CpuSet source"),
                        );
                    }
                    if gba.gpr(1) & align != 0 {
                        gba.log(
                            LogLevel::GameError,
                            format_args!("Misaligned CpuSet destination"),
                        );
                    }
                    gba.raise_swi();
                    return;
                }
            }
            GBA_SWI_GET_BIOS_CHECKSUM => {
                gba.set_gpr(0, GBA_BIOS_CHECKSUM);
                gba.set_gpr(1, 1);
                gba.set_gpr(3, GBA_SIZE_BIOS);
            }
            GBA_SWI_BG_AFFINE_SET => bg_affine_set(gba),
            GBA_SWI_OBJ_AFFINE_SET => obj_affine_set(gba),
            GBA_SWI_BIT_UNPACK => {
                if (gba.gpr(0) as i32) < GBA_BASE_EWRAM as i32 {
                    gba.log(LogLevel::GameError, format_args!("Bad BitUnPack source"));
                } else {
                    if !is_writable_region(gba.gpr(1)) {
                        gba.log(
                            LogLevel::GameError,
                            format_args!("Bad BitUnPack destination"),
                        );
                    }
                    un_bit_pack(gba);
                }
            }
            GBA_SWI_LZ77_UNCOMP_WRAM | GBA_SWI_LZ77_UNCOMP_VRAM => {
                if gba.gpr(0) & 0x0E00_0000 == 0 {
                    gba.log(LogLevel::GameError, format_args!("Bad LZ77 source"));
                } else {
                    if !is_writable_region(gba.gpr(1)) {
                        gba.log(LogLevel::GameError, format_args!("Bad LZ77 destination"));
                    }
                    use_stall = true;
                    un_lz77(
                        gba,
                        if immediate == GBA_SWI_LZ77_UNCOMP_WRAM {
                            1
                        } else {
                            2
                        },
                    );
                }
            }
            GBA_SWI_HUFFMAN_UNCOMP => {
                if gba.gpr(0) & 0x0E00_0000 == 0 {
                    gba.log(LogLevel::GameError, format_args!("Bad Huffman source"));
                } else {
                    if !is_writable_region(gba.gpr(1)) {
                        gba.log(LogLevel::GameError, format_args!("Bad Huffman destination"));
                    }
                    un_huffman(gba);
                }
            }
            GBA_SWI_RL_UNCOMP_WRAM | GBA_SWI_RL_UNCOMP_VRAM => {
                if gba.gpr(0) & 0x0E00_0000 == 0 {
                    gba.log(LogLevel::GameError, format_args!("Bad RL source"));
                } else {
                    if !is_writable_region(gba.gpr(1)) {
                        gba.log(LogLevel::GameError, format_args!("Bad RL destination"));
                    }
                    un_rl(
                        gba,
                        if immediate == GBA_SWI_RL_UNCOMP_WRAM {
                            1
                        } else {
                            2
                        },
                    );
                }
            }
            GBA_SWI_DIFF_8BIT_UNFILTER_WRAM
            | GBA_SWI_DIFF_8BIT_UNFILTER_VRAM
            | GBA_SWI_DIFF_16BIT_UNFILTER => {
                if gba.gpr(0) & 0x0E00_0000 == 0 {
                    gba.log(LogLevel::GameError, format_args!("Bad UnFilter source"));
                } else {
                    if !is_writable_region(gba.gpr(1)) {
                        gba.log(
                            LogLevel::GameError,
                            format_args!("Bad UnFilter destination"),
                        );
                    }
                    let inwidth = if immediate == GBA_SWI_DIFF_16BIT_UNFILTER {
                        2
                    } else {
                        1
                    };
                    let outwidth = if immediate == GBA_SWI_DIFF_8BIT_UNFILTER_WRAM {
                        1
                    } else {
                        2
                    };
                    un_filter(gba, inwidth, outwidth);
                }
            }
            GBA_SWI_SOUND_BIAS => {
                // SoundBias is mostly meaningless here.
                gba.log(
                    LogLevel::Stub,
                    format_args!("Stub software interrupt: SoundBias (19)"),
                );
            }
            GBA_SWI_MIDI_KEY_2_FREQ => midi_key_2_freq(gba),
            GBA_SWI_SOUND_DRIVER_GET_JUMP_LIST => {
                gba.raise_swi();
                return;
            }
            GBA_SWI_BUG_JUMP_TO_EWRAM => {
                bug_jump_to_ewram(gba);
                return;
            }
            _ => {
                gba.log(
                    LogLevel::Stub,
                    format_args!("Stub software interrupt: {immediate:02X}"),
                );
            }
        }

        if use_stall {
            if gba.bios_stall() >= 18 {
                gba.set_bios_stall(gba.bios_stall() - 18);
                let stall = gba.bios_stall();
                gba.add_cycles((stall & 3) as i32);
                gba.set_bios_stall(stall & !3);
                gba.raise_swi();
            } else {
                let stall = gba.bios_stall();
                gba.add_cycles(stall as i32);
                use_stall = false;
            }
        }
        if !use_stall {
            gba.add_cycles(45u32.wrapping_add(gba.active_nonseq_cycles16()) as i32);
            // Return cycles.
            match gba.execution_mode() {
                ExecutionMode::Arm => {
                    gba.add_cycles(
                        gba.active_nonseq_cycles32()
                            .wrapping_add(gba.active_seq_cycles32()) as i32,
                    );
                }
                ExecutionMode::Thumb => {
                    gba.add_cycles(
                        gba.active_nonseq_cycles16()
                            .wrapping_add(gba.active_seq_cycles16()) as i32,
                    );
                }
            }
        }
        gba.set_bios_prefetch(0xE3A0_2004);
    }

    /// Handles a 32-bit SWI (`GBASwi32`).
    pub fn swi32<G: Gba + ?Sized>(&mut self, gba: &mut G, immediate: i32) {
        self.swi16(gba, immediate >> 16);
    }
}

/// Computes the BIOS checksum (`GBAChecksum`).
///
/// `size` is in bytes, like the C function; only whole words are read from `memory`.
pub fn checksum(memory: &[u32], size: usize) -> u32 {
    let mut sum = 0u32;
    let mut offset = 0usize;
    while offset < size {
        sum = sum.wrapping_add(memory[offset >> 2]);
        offset += 4;
    }
    sum
}

/// Converts a float to `int32_t` with the x64/MSVC conversion behavior used by the C original:
/// out-of-range and NaN values become `INT32_MIN` (`cvttss2si`).
pub fn trunc_f32_i32(value: f32) -> i32 {
    if value.is_nan() || value < -2_147_483_648.0 || value >= 2_147_483_648.0 {
        i32::MIN
    } else {
        value as i32
    }
}

/// Converts a float to `int16_t` through [`trunc_f32_i32`], which is how the compiler lowers a
/// direct float-to-short conversion: out-of-range values keep the low 16 bits of `INT32_MIN`.
pub fn trunc_f32_i16(value: f32) -> i16 {
    trunc_f32_i32(value) as i16
}

fn is_writable_region(address: u32) -> bool {
    // `cpu->gprs` is `int32_t` in the C original, so the region shift is arithmetic.
    matches!((address as i32) >> BASE_OFFSET, 2 | 3 | 6)
}

fn mul_wait(r: i32) -> u32 {
    let r = r as u32;
    if (r & 0xFFFF_FF00) == 0xFFFF_FF00 || (r & 0xFFFF_FF00) == 0 {
        1
    } else if (r & 0xFFFF_0000) == 0xFFFF_0000 || (r & 0xFFFF_0000) == 0 {
        2
    } else if (r & 0xFF00_0000) == 0xFF00_0000 || (r & 0xFF00_0000) == 0 {
        3
    } else {
        4
    }
}

fn register_ram_reset<G: Gba + ?Sized>(gba: &mut G) {
    let registers = gba.gpr(0);
    gba.store16(GBA_BASE_IO | GBA_REG_DISPCNT, 0x0080, None);

    if registers & 0x01 != 0 {
        gba.wram().fill(0);
    }
    if registers & 0x02 != 0 {
        gba.iwram()[..GBA_SIZE_IWRAM - 0x200].fill(0);
    }
    if registers & 0x04 != 0 {
        gba.palette().fill(0);
    }
    if registers & 0x08 != 0 {
        gba.vram().fill(0);
    }
    if registers & 0x10 != 0 {
        gba.oam().fill(0);
    }
    if registers & 0x20 != 0 {
        gba.store16(GBA_BASE_IO | GBA_REG_SIOCNT, 0x0000, None);
        gba.store16(GBA_BASE_IO | GBA_REG_RCNT, RCNT_INITIAL, None);
        gba.store16(GBA_BASE_IO | GBA_REG_SIOMLT_SEND, 0, None);
        gba.store16(GBA_BASE_IO | GBA_REG_JOYCNT, 0, None);
        gba.store32(GBA_BASE_IO | GBA_REG_JOY_RECV_LO, 0, None);
        gba.store32(GBA_BASE_IO | GBA_REG_JOY_TRANS_LO, 0, None);
    }
    if registers & 0x40 != 0 {
        for &offset in SOUND_RESET_REGISTERS {
            gba.store16(GBA_BASE_IO | offset, 0, None);
        }
        gba.store16(GBA_BASE_IO | GBA_REG_SOUNDBIAS, 0x200, None);
        gba.wavedata().fill(0);
    }
    if registers & 0x80 != 0 {
        for &(offset, value) in VIDEO_RESET_MAIN {
            gba.store16(GBA_BASE_IO | offset, value, None);
        }
        gba.store32(GBA_BASE_IO | 0x028, 0, None); // BG2X
        gba.store32(GBA_BASE_IO | 0x02C, 0, None); // BG2Y
        for &(offset, value) in VIDEO_RESET_BG3 {
            gba.store16(GBA_BASE_IO | offset, value, None);
        }
        gba.store32(GBA_BASE_IO | 0x038, 0, None); // BG3X
        gba.store32(GBA_BASE_IO | 0x03C, 0, None); // BG3Y
        for &(offset, value) in VIDEO_RESET_WINDOWS {
            gba.store16(GBA_BASE_IO | offset, value, None);
        }
        for &offset in DMA_RESET_REGISTERS {
            gba.store16(GBA_BASE_IO | offset, 0, None);
        }
        for &offset in TIMER_RESET_REGISTERS {
            gba.store16(GBA_BASE_IO | offset, 0, None);
        }
        gba.store16(GBA_BASE_IO | 0x200, 0, None); // IE
        gba.store16(GBA_BASE_IO | 0x202, 0xFFFF, None); // IF
        gba.store16(GBA_BASE_IO | 0x204, 0, None); // WAITCNT
        gba.store16(GBA_BASE_IO | 0x208, 0, None); // IME
    }
    if registers & 0x9C != 0 {
        gba.video_reset();
        gba.write_video_register(GBA_REG_DISPCNT, gba.io16((GBA_REG_DISPCNT >> 1) as usize));
        let mut i = GBA_REG_BG0CNT;
        while i < GBA_REG_SOUND1CNT_LO {
            gba.write_video_register(i, gba.io16((i >> 1) as usize));
            i += 2;
        }
    }
}

const SOUND_RESET_REGISTERS: &[u32] = &[
    0x060, 0x062, 0x064, 0x068, 0x06C, 0x070, 0x072, 0x074, 0x078, 0x07C, 0x080, 0x082, 0x084,
];

const VIDEO_RESET_MAIN: &[(u32, u16)] = &[
    (0x004, 0),     // DISPSTAT
    (0x006, 0),     // VCOUNT
    (0x008, 0),     // BG0CNT
    (0x00A, 0),     // BG1CNT
    (0x00C, 0),     // BG2CNT
    (0x00E, 0),     // BG3CNT
    (0x010, 0),     // BG0HOFS
    (0x012, 0),     // BG0VOFS
    (0x014, 0),     // BG1HOFS
    (0x016, 0),     // BG1VOFS
    (0x018, 0),     // BG2HOFS
    (0x01A, 0),     // BG2VOFS
    (0x01C, 0),     // BG3HOFS
    (0x01E, 0),     // BG3VOFS
    (0x020, 0x100), // BG2PA
    (0x022, 0),     // BG2PB
    (0x024, 0),     // BG2PC
    (0x026, 0x100), // BG2PD
];

const VIDEO_RESET_BG3: &[(u32, u16)] = &[
    (0x030, 0x100), // BG3PA
    (0x032, 0),     // BG3PB
    (0x034, 0),     // BG3PC
    (0x036, 0x100), // BG3PD
];

const VIDEO_RESET_WINDOWS: &[(u32, u16)] = &[
    (0x040, 0), // WIN0H
    (0x042, 0), // WIN1H
    (0x044, 0), // WIN0V
    (0x046, 0), // WIN1V
    (0x048, 0), // WININ
    (0x04A, 0), // WINOUT
    (0x04C, 0), // MOSAIC
    (0x050, 0), // BLDCNT
    (0x052, 0), // BLDALPHA
    (0x054, 0), // BLDY
];

const DMA_RESET_REGISTERS: &[u32] = &[
    0x0B0, 0x0B2, 0x0B4, 0x0B6, 0x0B8, 0x0BA, 0x0BC, 0x0BE, 0x0C0, 0x0C2, 0x0C4, 0x0C6, 0x0C8,
    0x0CA, 0x0CC, 0x0CE, 0x0D0, 0x0D2, 0x0D4, 0x0D6, 0x0D8, 0x0DA, 0x0DC, 0x0DE,
];

const TIMER_RESET_REGISTERS: &[u32] = &[0x100, 0x102, 0x104, 0x106, 0x108, 0x10A, 0x10C, 0x10E];

fn bg_affine_set<G: Gba + ?Sized>(gba: &mut G) {
    let mut count = gba.gpr(2) as i32;
    let mut offset = gba.gpr(0);
    let mut destination = gba.gpr(1);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::System);
    while count > 0 {
        count -= 1;
        // [ sx   0  0 ]   [ cos(theta)  -sin(theta)  0 ]   [ 1  0  cx - ox ]   [ A B rx ]
        // [  0  sy  0 ] * [ sin(theta)   cos(theta)  0 ] * [ 0  1  cy - oy ] = [ C D ry ]
        // [  0   0  1 ]   [     0            0       1 ]   [ 0  0     1    ]   [ 0 0  1 ]
        let ox = (gba.load32(offset, None) as i32) as f32 / 256.0;
        let oy = (gba.load32(offset.wrapping_add(4), None) as i32) as f32 / 256.0;
        let cx = (gba.load16(offset.wrapping_add(8), None) as u16 as i16) as f32;
        let cy = (gba.load16(offset.wrapping_add(10), None) as u16 as i16) as f32;
        let sx = (gba.load16(offset.wrapping_add(12), None) as u16 as i16) as f32 / 256.0;
        let sy = (gba.load16(offset.wrapping_add(14), None) as u16 as i16) as f32 / 256.0;
        let theta = ((gba.load16(offset.wrapping_add(16), None) >> 8) as f32 / 128.0)
            * std::f32::consts::PI;
        offset = offset.wrapping_add(20);

        // Rotation.
        let mut a = theta.cos();
        let mut d = a;
        let mut b = theta.sin();
        let mut c = b;
        // Scale.
        a *= sx;
        b *= -sx;
        c *= sy;
        d *= sy;
        // Translate.
        let rx = ox - (a * cx + b * cy);
        let ry = oy - (c * cx + d * cy);

        gba.store16(destination, trunc_f32_i16(a * 256.0) as u16, None);
        gba.store16(
            destination.wrapping_add(2),
            trunc_f32_i16(b * 256.0) as u16,
            None,
        );
        gba.store16(
            destination.wrapping_add(4),
            trunc_f32_i16(c * 256.0) as u16,
            None,
        );
        gba.store16(
            destination.wrapping_add(6),
            trunc_f32_i16(d * 256.0) as u16,
            None,
        );
        gba.store32(
            destination.wrapping_add(8),
            trunc_f32_i32(rx * 256.0) as u32,
            None,
        );
        gba.store32(
            destination.wrapping_add(12),
            trunc_f32_i32(ry * 256.0) as u32,
            None,
        );
        destination = destination.wrapping_add(16);
    }
    gba.set_access_source(old_access);
}

fn obj_affine_set<G: Gba + ?Sized>(gba: &mut G) {
    let mut count = gba.gpr(2) as i32;
    let mut offset = gba.gpr(0);
    let mut destination = gba.gpr(1);
    let diff = gba.gpr(3);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::System);
    while count > 0 {
        count -= 1;
        // [ sx   0 ]   [ cos(theta)  -sin(theta) ]   [ A B ]
        // [  0  sy ] * [ sin(theta)   cos(theta) ] = [ C D ]
        let sx = (gba.load16(offset, None) as u16 as i16) as f32 / 256.0;
        let sy = (gba.load16(offset.wrapping_add(2), None) as u16 as i16) as f32 / 256.0;
        let theta =
            ((gba.load16(offset.wrapping_add(4), None) >> 8) as f32 / 128.0) * std::f32::consts::PI;
        offset = offset.wrapping_add(8);

        // Rotation.
        let mut a = theta.cos();
        let mut d = a;
        let mut b = theta.sin();
        let mut c = b;
        // Scale.
        a *= sx;
        b *= -sx;
        c *= sy;
        d *= sy;

        gba.store16(destination, trunc_f32_i16(a * 256.0) as u16, None);
        gba.store16(
            destination.wrapping_add(diff),
            trunc_f32_i16(b * 256.0) as u16,
            None,
        );
        gba.store16(
            destination.wrapping_add(diff.wrapping_mul(2)),
            trunc_f32_i16(c * 256.0) as u16,
            None,
        );
        gba.store16(
            destination.wrapping_add(diff.wrapping_mul(3)),
            trunc_f32_i16(d * 256.0) as u16,
            None,
        );
        destination = destination.wrapping_add(diff.wrapping_mul(4));
    }
    gba.set_access_source(old_access);
}

fn midi_key_2_freq<G: Gba + ?Sized>(gba: &mut G) {
    let old_region = gba.active_region();
    gba.set_active_region(0);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::System);
    let key = gba.load32(gba.gpr(0).wrapping_add(4), None);
    gba.set_access_source(old_access);
    gba.set_active_region(old_region);

    let exponent = (180.0f32 - gba.gpr(1) as f32 - gba.gpr(2) as f32 / 256.0) / 12.0;
    let value = key as f32 / exponent.exp2();
    // The destination is `cpu->gprs[0]`, an int32_t, so out-of-range results saturate to
    // INT32_MIN like the x64 C conversion.
    gba.set_gpr(0, trunc_f32_i32(value) as u32);
}

fn div<G: Gba + ?Sized>(gba: &mut G, num: i32, denom: i32) {
    if denom == 0 {
        if num == 0 || num == -1 || num == 1 {
            gba.log(
                LogLevel::GameError,
                format_args!("Attempting to divide {num} by zero!"),
            );
        } else {
            gba.log(
                LogLevel::Fatal,
                format_args!("Attempting to divide {num} by zero!"),
            );
        }
        // If abs(num) > 1, this should hang, but that would be painful to emulate in HLE, and no
        // game will get into a state under normal operation where it hangs.
        gba.set_gpr(0, if num < 0 { u32::MAX } else { 1 });
        gba.set_gpr(1, num as u32);
        gba.set_gpr(3, 1);
    } else if denom == -1 && num == i32::MIN {
        gba.log(
            LogLevel::GameError,
            format_args!("Attempting to divide INT_MIN by -1!"),
        );
        gba.set_gpr(0, i32::MIN as u32);
        gba.set_gpr(1, 0);
        gba.set_gpr(3, i32::MIN as u32);
    } else {
        let quot = num / denom;
        let rem = num % denom;
        gba.set_gpr(0, quot as u32);
        gba.set_gpr(1, rem as u32);
        gba.set_gpr(3, quot.wrapping_abs() as u32);
    }
    let mut loops = (denom as u32).leading_zeros() as i32 - (num as u32).leading_zeros() as i32;
    if loops < 1 {
        loops = 1;
    }
    gba.set_bios_stall((4u32.wrapping_add(13u32.wrapping_mul(loops as u32))).wrapping_add(7));
}

fn arc_tan(i: i32, r1: Option<&mut i32>, r3: Option<&mut i32>, cycles: &mut u32) -> i16 {
    let mut current_cycles = 37u32;
    current_cycles = current_cycles.wrapping_add(mul_wait(i.wrapping_mul(i)));
    let a = ((i.wrapping_mul(i)) >> 14).wrapping_neg();
    current_cycles = current_cycles.wrapping_add(mul_wait(0xA9i32.wrapping_mul(a)));
    let mut b = ((0xA9i32.wrapping_mul(a)) >> 14).wrapping_add(0x390);
    current_cycles = current_cycles.wrapping_add(mul_wait(b.wrapping_mul(a)));
    b = ((b.wrapping_mul(a)) >> 14).wrapping_add(0x91C);
    current_cycles = current_cycles.wrapping_add(mul_wait(b.wrapping_mul(a)));
    b = ((b.wrapping_mul(a)) >> 14).wrapping_add(0xFB6);
    current_cycles = current_cycles.wrapping_add(mul_wait(b.wrapping_mul(a)));
    b = ((b.wrapping_mul(a)) >> 14).wrapping_add(0x16AA);
    current_cycles = current_cycles.wrapping_add(mul_wait(b.wrapping_mul(a)));
    b = ((b.wrapping_mul(a)) >> 14).wrapping_add(0x2081);
    current_cycles = current_cycles.wrapping_add(mul_wait(b.wrapping_mul(a)));
    b = ((b.wrapping_mul(a)) >> 14).wrapping_add(0x3651);
    current_cycles = current_cycles.wrapping_add(mul_wait(b.wrapping_mul(a)));
    b = ((b.wrapping_mul(a)) >> 14).wrapping_add(0xA2F9);
    if let Some(r1) = r1 {
        *r1 = a;
    }
    if let Some(r3) = r3 {
        *r3 = b;
    }
    *cycles = current_cycles;
    (i.wrapping_mul(b) >> 16) as i16
}

fn arc_tan2(x: i32, y: i32, r1: Option<&mut i32>, cycles: &mut u32) -> i16 {
    if y == 0 {
        *cycles = 11;
        if x >= 0 {
            return 0;
        }
        return 0x8000u16 as i16;
    }
    if x == 0 {
        *cycles = 11;
        if y >= 0 {
            return 0x4000;
        }
        return 0xC000u16 as i16;
    }
    if y >= 0 {
        if x >= 0 {
            if x >= y {
                return arc_tan(y.wrapping_shl(14).wrapping_div(x), r1, None, cycles);
            }
        } else if x.wrapping_neg() >= y {
            return (arc_tan(y.wrapping_shl(14).wrapping_div(x), r1, None, cycles) as i32)
                .wrapping_add(0x8000) as i16;
        }
        return (0x4000i32 - arc_tan(x.wrapping_shl(14).wrapping_div(y), r1, None, cycles) as i32)
            as i16;
    }
    if x <= 0 {
        if x.wrapping_neg() > y.wrapping_neg() {
            return (arc_tan(y.wrapping_shl(14).wrapping_div(x), r1, None, cycles) as i32)
                .wrapping_add(0x8000) as i16;
        }
    } else if x >= y.wrapping_neg() {
        return (arc_tan(y.wrapping_shl(14).wrapping_div(x), r1, None, cycles) as i32)
            .wrapping_add(0x10000) as i16;
    }
    (0xC000i32 - arc_tan(x.wrapping_shl(14).wrapping_div(y), r1, None, cycles) as i32) as i16
}

fn sqrt(x: u32, cycles: &mut u32) -> i32 {
    if x == 0 {
        *cycles = 53;
        return 0;
    }
    let mut current_cycles = 15i32;
    let mut upper = x;
    let mut bound: u32 = 1;
    while bound < upper {
        upper >>= 1;
        bound <<= 1;
        current_cycles += 6;
    }
    loop {
        current_cycles += 6;
        upper = x;
        let mut accum: u32 = 0;
        let mut lower = bound;
        loop {
            current_cycles += 5;
            let old_lower = lower;
            if lower <= upper >> 1 {
                lower <<= 1;
            }
            if old_lower >= upper >> 1 {
                break;
            }
        }
        loop {
            current_cycles += 8;
            accum <<= 1;
            if upper >= lower {
                accum += 1;
                upper -= lower;
            }
            if lower == bound {
                break;
            }
            lower >>= 1;
        }
        let old_bound = bound;
        bound = bound.wrapping_add(accum);
        bound >>= 1;
        if bound >= old_bound {
            bound = old_bound;
            break;
        }
    }
    *cycles = current_cycles as u32;
    bound as i32
}

fn un_lz77<G: Gba + ?Sized>(gba: &mut G, width: i32) {
    let mut source = gba.gpr(0);
    let mut dest = gba.gpr(1);
    let mut cycles = 20i32;
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::Decompress);
    let header = gba.load32(source, Some(&mut cycles));
    let mut remaining = ((header & 0xFFFF_FF00) >> 8) as i32;
    // The signature byte (0x10) is assumed to be correct.
    let mut blockheader = 0i32;
    source = source.wrapping_add(4);
    let mut blocks_remaining = 0i32;
    let mut halfword = 0i32;
    while remaining > 0 {
        cycles += 14;
        if blocks_remaining != 0 {
            cycles += 18;
            if blockheader & 0x80 != 0 {
                // Compressed.
                let block = gba.load8(source.wrapping_add(1), Some(&mut cycles))
                    | (gba.load8(source, Some(&mut cycles)) << 8);
                source = source.wrapping_add(2);
                let mut disp = dest.wrapping_sub(block & 0x0FFF).wrapping_sub(1);
                let mut bytes = ((block >> 12) as i32) + 3;
                while bytes > 0 {
                    bytes -= 1;
                    cycles += 10;
                    if remaining != 0 {
                        remaining -= 1;
                    } else {
                        gba.log(LogLevel::GameError, format_args!(
                            "Improperly compressed LZ77 data at {:08X}. This will lead to a buffer overrun at {:08X} and may crash on hardware.",
                            gba.gpr(0), gba.gpr(1)
                        ));
                        if gba.vba_bug_compat() {
                            break;
                        }
                    }
                    if width == 2 {
                        let mut byte =
                            gba.load16(disp & !1, Some(&mut cycles)) as u16 as i16 as i32;
                        if dest & 1 != 0 {
                            byte >>= (disp & 1) * 8;
                            halfword |= byte << 8;
                            gba.store16(dest ^ 1, halfword as u16, Some(&mut cycles));
                        } else {
                            byte >>= (disp & 1) * 8;
                            halfword = byte & 0xFF;
                        }
                        cycles += 4;
                    } else {
                        let byte = gba.load8(disp, Some(&mut cycles));
                        gba.store8(dest, byte as u8, Some(&mut cycles));
                    }
                    disp = disp.wrapping_add(1);
                    dest = dest.wrapping_add(1);
                }
            } else {
                // Uncompressed.
                let byte = gba.load8(source, Some(&mut cycles));
                source = source.wrapping_add(1);
                if width == 2 {
                    if dest & 1 != 0 {
                        halfword |= (byte as i32) << 8;
                        gba.store16(dest ^ 1, halfword as u16, Some(&mut cycles));
                    } else {
                        halfword = byte as i32;
                    }
                } else {
                    gba.store8(dest, byte as u8, Some(&mut cycles));
                }
                dest = dest.wrapping_add(1);
                remaining -= 1;
            }
            blockheader <<= 1;
            blocks_remaining -= 1;
        } else {
            blockheader = gba.load8(source, Some(&mut cycles)) as i32;
            source = source.wrapping_add(1);
            blocks_remaining = 8;
        }
    }
    gba.set_access_source(old_access);
    gba.set_gpr(0, source);
    gba.set_gpr(1, dest);
    gba.set_gpr(3, 0);
    gba.set_bios_stall(cycles as u32);
}

fn un_huffman<G: Gba + ?Sized>(gba: &mut G) {
    let source_start = gba.gpr(0) & 0xFFFF_FFFC;
    let mut dest = gba.gpr(1);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::Decompress);
    let header = gba.load32(source_start, None);
    let mut remaining = (header >> 8) as i32;
    let mut bits = header & 0xF;
    if bits == 0 {
        gba.log(LogLevel::GameError, format_args!("Invalid Huffman bits"));
        bits = 8;
    }
    if 32 % bits != 0 || bits == 1 {
        gba.log(
            LogLevel::Stub,
            format_args!("Unimplemented unaligned Huffman"),
        );
        gba.set_access_source(old_access);
        return;
    }
    // The signature byte (0x20) is assumed to be correct.
    let treesize = ((gba.load8(source_start.wrapping_add(4), None) & 0xFF) << 1) + 1;
    let mut block = 0u32;
    let tree_base = source_start.wrapping_add(5);
    let mut source = source_start.wrapping_add(5).wrapping_add(treesize);
    let mut n_pointer = tree_base;
    let mut node = gba.load8(n_pointer, None) as u8;
    let mut bits_seen = 0u32;
    while remaining > 0 {
        let mut bitstream = gba.load32(source, None);
        source = source.wrapping_add(4);
        for _ in 0..32 {
            if remaining <= 0 {
                break;
            }
            let next = (n_pointer & !1) + (node & 0x3F) as u32 * 2 + 2;
            let read_bits;
            if bitstream & 0x8000_0000 != 0 {
                // Go right.
                if node & 0x40 != 0 {
                    read_bits = gba.load8(next.wrapping_add(1), None);
                } else {
                    n_pointer = next.wrapping_add(1);
                    node = gba.load8(n_pointer, None) as u8;
                    bitstream <<= 1;
                    continue;
                }
            } else {
                // Go left.
                if node & 0x80 != 0 {
                    read_bits = gba.load8(next, None);
                } else {
                    n_pointer = next;
                    node = gba.load8(n_pointer, None) as u8;
                    bitstream <<= 1;
                    continue;
                }
            }

            block |= (read_bits & ((1u32 << bits) - 1)) << bits_seen;
            bits_seen += bits;
            n_pointer = tree_base;
            node = gba.load8(n_pointer, None) as u8;
            if bits_seen == 32 {
                bits_seen = 0;
                gba.store32(dest, block, None);
                dest = dest.wrapping_add(4);
                remaining -= 4;
                block = 0;
            }
            bitstream <<= 1;
        }
    }
    gba.set_access_source(old_access);
    gba.set_gpr(0, source);
    gba.set_gpr(1, dest);
}

fn un_rl<G: Gba + ?Sized>(gba: &mut G, width: i32) {
    let mut source = gba.gpr(0);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::Decompress);
    let header = gba.load32(source & 0xFFFF_FFFC, None);
    let mut remaining = ((header & 0xFFFF_FF00) >> 8) as i32;
    let mut padding = (4 - remaining) & 0x3;
    // The signature byte (0x30) is assumed to be correct.
    source = source.wrapping_add(4);
    let mut dest = gba.gpr(1);
    let mut halfword = 0i32;
    while remaining > 0 {
        let mut blockheader = gba.load8(source, None) as i32;
        source = source.wrapping_add(1);
        if blockheader & 0x80 != 0 {
            // Compressed.
            blockheader = (blockheader & 0x7F) + 3;
            let block = gba.load8(source, None) as i32;
            source = source.wrapping_add(1);
            while blockheader > 0 && remaining > 0 {
                blockheader -= 1;
                remaining -= 1;
                if width == 2 {
                    if dest & 1 != 0 {
                        halfword |= block << 8;
                        gba.store16(dest ^ 1, halfword as u16, None);
                    } else {
                        halfword = block;
                    }
                } else {
                    gba.store8(dest, block as u8, None);
                }
                dest = dest.wrapping_add(1);
            }
        } else {
            // Uncompressed.
            blockheader += 1;
            while blockheader > 0 && remaining > 0 {
                blockheader -= 1;
                remaining -= 1;
                let byte = gba.load8(source, None) as i32;
                source = source.wrapping_add(1);
                if width == 2 {
                    if dest & 1 != 0 {
                        halfword |= byte << 8;
                        gba.store16(dest ^ 1, halfword as u16, None);
                    } else {
                        halfword = byte;
                    }
                } else {
                    gba.store8(dest, byte as u8, None);
                }
                dest = dest.wrapping_add(1);
            }
        }
    }
    if width == 2 {
        if dest & 1 != 0 {
            padding -= 1;
            dest = dest.wrapping_add(1);
        }
        while padding > 0 {
            gba.store16(dest, 0, None);
            dest = dest.wrapping_add(2);
            padding -= 2;
        }
    } else {
        while padding > 0 {
            gba.store8(dest, 0, None);
            dest = dest.wrapping_add(1);
            padding -= 1;
        }
    }
    gba.set_access_source(old_access);
    gba.set_gpr(0, source);
    gba.set_gpr(1, dest);
}

fn un_filter<G: Gba + ?Sized>(gba: &mut G, inwidth: i32, outwidth: i32) {
    let source_start = gba.gpr(0) & 0xFFFF_FFFC;
    let mut dest = gba.gpr(1);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::Decompress);
    let header = gba.load32(source_start, None);
    let mut remaining = (header >> 8) as i32;
    // The signature nybble (0x8) is assumed to be correct.
    let mut halfword = 0u16;
    let mut old = 0u16;
    let mut source = source_start.wrapping_add(4);
    while remaining > 0 {
        let mut new = if inwidth == 1 {
            gba.load8(source, None) as u16
        } else {
            gba.load16(source, None) as u16
        };
        new = new.wrapping_add(old);
        if outwidth > inwidth {
            halfword >>= 8;
            halfword |= new << 8;
            if source & 1 != 0 {
                gba.store16(dest, halfword, None);
                dest = dest.wrapping_add(outwidth as u32);
                remaining -= outwidth;
            }
        } else if outwidth == 1 {
            gba.store8(dest, new as u8, None);
            dest = dest.wrapping_add(1);
            remaining -= 1;
        } else {
            gba.store16(dest, new, None);
            dest = dest.wrapping_add(outwidth as u32);
            remaining -= outwidth;
        }
        old = new;
        source = source.wrapping_add(inwidth as u32);
    }
    gba.set_access_source(old_access);
    gba.set_gpr(0, source);
    gba.set_gpr(1, dest);
}

fn un_bit_pack<G: Gba + ?Sized>(gba: &mut G) {
    let mut source = gba.gpr(0);
    let mut dest = gba.gpr(1);
    let info = gba.gpr(2);
    let old_access = gba.access_source();
    gba.set_access_source(AccessSource::Decompress);
    let mut source_len = gba.load16(info, None) & 0xFFFF;
    let source_width = gba.load8(info.wrapping_add(2), None) & 0xFF;
    let dest_width = gba.load8(info.wrapping_add(3), None) & 0xFF;
    if !matches!(source_width, 1 | 2 | 4 | 8) {
        gba.log(
            LogLevel::GameError,
            format_args!("Bad BitUnPack source width: {source_width}"),
        );
        gba.set_access_source(old_access);
        return;
    }
    if !matches!(dest_width, 1 | 2 | 4 | 8 | 16 | 32) {
        gba.log(
            LogLevel::GameError,
            format_args!("Bad BitUnPack destination width: {dest_width}"),
        );
        gba.set_access_source(old_access);
        return;
    }
    let bias = gba.load32(info.wrapping_add(4), None);
    let mut input = 0u32;
    let mut output = 0u32;
    let mut bits_remaining = 0i32;
    let mut bits_eaten = 0i32;
    while source_len > 0 || bits_remaining != 0 {
        if bits_remaining == 0 {
            input = gba.load8(source, None);
            bits_remaining = 8;
            source = source.wrapping_add(1);
            source_len -= 1;
        }
        let mut scaled = input & ((1u32 << source_width) - 1);
        input >>= source_width;
        if scaled != 0 || bias & 0x8000_0000 != 0 {
            scaled = scaled.wrapping_add(bias & 0x7FFF_FFFF);
        }
        bits_remaining -= source_width as i32;
        output |= scaled << bits_eaten;
        bits_eaten += dest_width as i32;
        if bits_eaten == 32 {
            gba.store32(dest, output, None);
            bits_eaten = 0;
            output = 0;
            dest = dest.wrapping_add(4);
        }
    }
    gba.set_access_source(old_access);
    gba.set_gpr(0, source);
    gba.set_gpr(1, dest);
}

fn bug_jump_to_ewram<G: Gba + ?Sized>(gba: &mut G) {
    // Simulate the GBA BIOS SWI entry.
    gba.raise_swi();

    // Save the regs that the BIOS uses: push {r11, r12, lr}.
    let sp = gba.store_multiple_db(gba.gpr(13), (1 << 11) | (1 << 12) | (1 << 14));
    gba.set_gpr(13, sp);

    // Save the SPSR to stack.
    gba.set_gpr(11, gba.spsr());
    let sp = gba.store_multiple_db(gba.gpr(13), 1 << 11);
    gba.set_gpr(13, sp);

    // Switch from SVC to SYSTEM mode, keeping the IRQ dis/enabled as before.
    let mut mode = gba.gpr(11) & 0x80;
    mode |= MODE_SYSTEM as u32;
    gba.set_gpr(11, mode);
    gba.set_cpsr(mode);
    gba.read_cpsr();

    // Save SYSTEM mode `lr` to stack (and r2 for some reason).
    let sp = gba.store_multiple_db(gba.gpr(13), (1 << 2) | (1 << 14));
    gba.set_gpr(13, sp);

    // Set LR to hle-bios.s:54 / swi_complete.
    gba.set_gpr(14, 0xA4);

    // The address in EWRAM this will jump to.
    gba.set_gpr(12, 0x0200_2040);

    // Jump to it.
    gba.set_gpr(15, 0x0200_2040);
    gba.write_pc();
}
