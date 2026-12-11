#![forbid(unsafe_code)]
//! Rust port of mGBA's ARM CPU frame, from `src/arm/arm.c` and
//! `include/mgba/internal/arm/arm.h`.
//!
//! [`Arm`] owns the register file, the banked registers, the prefetch slots and the cycle
//! counters. Everything outside that frame is behind two seams: [`Memory`] is the callback
//! table the C core reaches through `struct ARMMemory`, and [`InterruptHandler`] is the
//! `struct ARMInterruptHandler` half used by this file. [`CpuComponent`] mirrors the component
//! slots driven by `ARMInit`, `ARMDeinit` and the hotplug entry points.
//!
//! The instruction tables themselves are not part of `arm.c`; the step and run entry points
//! therefore take the instruction dispatch as a closure, so the fetch, condition and cycle
//! accounting can be ported without pulling in the ISA tables.
//!
//! # ABI and savestate layout
//!
//! [`CpuState`] is `#[repr(C)]` and mirrors the state prefix of `struct ARMCore` byte for byte:
//! `gprs[16]`, `cpsr`, `spsr`, `cycles`, `nextEvent`, `halted`, `bankedRegisters[6][7]`,
//! `bankedSPSRs[6]`, `shifterOperand`, `shifterCarryOut`, `prefetch[2]`, `executionMode` and
//! `privilegeMode`. [`CpuSavestate`] mirrors the `cpu` block of `struct GBASerializedState`.
//! Both are checked against the C offsets by the differential tests.
//!
//! The C `activeRegion` pointer and all function pointers are replaced by the [`Memory`] trait;
//! that is why [`Arm`] itself is not an `ARMCore` ABI type.

use std::fmt;

/// General-purpose register index of the stack pointer.
pub const ARM_SP: usize = 13;
/// General-purpose register index of the link register.
pub const ARM_LR: usize = 14;
/// General-purpose register index of the program counter.
pub const ARM_PC: usize = 15;

/// Instruction width in ARM mode.
pub const WORD_SIZE_ARM: u32 = 4;
/// Instruction width in Thumb mode.
pub const WORD_SIZE_THUMB: u32 = 2;

/// Reset exception vector.
pub const BASE_RESET: u32 = 0x0000_0000;
/// Undefined-instruction exception vector.
pub const BASE_UNDEF: u32 = 0x0000_0004;
/// Software-interrupt exception vector.
pub const BASE_SWI: u32 = 0x0000_0008;
/// Prefetch-abort exception vector.
pub const BASE_PABT: u32 = 0x0000_000C;
/// Data-abort exception vector.
pub const BASE_DABT: u32 = 0x0000_0010;
/// IRQ exception vector.
pub const BASE_IRQ: u32 = 0x0000_0018;
/// FIQ exception vector.
pub const BASE_FIQ: u32 = 0x0000_001C;

/// Instruction set, matching `enum ExecutionMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ExecutionMode {
    /// 32-bit ARM instructions.
    #[default]
    Arm = 0,
    /// 16-bit Thumb instructions.
    Thumb = 1,
}

impl ExecutionMode {
    /// Interprets the CPSR `T` bit (`0` = ARM, `1` = Thumb).
    #[must_use]
    pub const fn from_thumb(t: bool) -> Self {
        if t {
            ExecutionMode::Thumb
        } else {
            ExecutionMode::Arm
        }
    }
}

/// Processor mode, matching `enum PrivilegeMode`.
///
/// The C core stores the five CPSR mode bits directly and `_ARMReadCPSR` can feed an
/// architecturally invalid pattern back into `ARMSetPrivilegeMode`, so this is a transparent
/// newtype rather than a closed enum. The named modes are the ones in `arm.h`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct PrivilegeMode(pub i32);

impl PrivilegeMode {
    /// User mode.
    pub const USER: Self = Self(0x10);
    /// Fast-interrupt mode.
    pub const FIQ: Self = Self(0x11);
    /// Interrupt mode.
    pub const IRQ: Self = Self(0x12);
    /// Supervisor mode.
    pub const SUPERVISOR: Self = Self(0x13);
    /// Abort mode.
    pub const ABORT: Self = Self(0x17);
    /// Undefined-instruction mode.
    pub const UNDEFINED: Self = Self(0x1B);
    /// System mode.
    pub const SYSTEM: Self = Self(0x1F);

    /// The raw mode bits.
    #[must_use]
    pub const fn bits(self) -> i32 {
        self.0
    }

    /// The raw mode bits as a CPSR field value.
    #[must_use]
    pub const fn packed(self) -> u32 {
        self.0 as u32 & 0x1F
    }
}

/// The bank selected by a processor mode, matching `enum RegisterBank`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum RegisterBank {
    /// User and System mode use the main register file.
    #[default]
    None = 0,
    /// FIQ mode.
    Fiq = 1,
    /// IRQ mode.
    Irq = 2,
    /// Supervisor mode.
    Supervisor = 3,
    /// Abort mode.
    Abort = 4,
    /// Undefined-instruction mode.
    Undefined = 5,
}

/// Selects the banked register set for a mode, matching `ARMSelectBank`.
#[must_use]
pub const fn select_bank(mode: PrivilegeMode) -> RegisterBank {
    match mode.0 {
        0x10 | 0x1F => RegisterBank::None,
        0x11 => RegisterBank::Fiq,
        0x12 => RegisterBank::Irq,
        0x13 => RegisterBank::Supervisor,
        0x17 => RegisterBank::Abort,
        0x1B => RegisterBank::Undefined,
        // This should be unreachable for the architectural modes; the C helper does the same
        // fallback for arbitrary CPSR mode bits.
        _ => RegisterBank::None,
    }
}

/// Direction of an LDM/STM transfer, matching `enum LSMDirection`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum LsmDirection {
    /// Increment after.
    #[default]
    Ia = 0,
    /// Increment before.
    Ib = 1,
    /// Decrement after.
    Da = 2,
    /// Decrement before.
    Db = 3,
}

impl LsmDirection {
    /// The `LSM_B` alias (increment before).
    pub const B: Self = Self::Ib;
    /// The `LSM_D` alias (decrement after).
    pub const D: Self = Self::Da;
}

/// Source of a memory access, matching `enum mMemoryAccessSource`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum AccessSource {
    /// Unknown or debugger access.
    #[default]
    Unknown = 0,
    /// Instruction fetch.
    Program = 1,
    /// DMA.
    Dma = 2,
    /// System access.
    System = 3,
    /// BIOS decompression.
    Decompress = 4,
    /// BIOS copy.
    Copy = 5,
}

/// The packed program status register, matching `union PSR`.
///
/// The C union exposes bitfields and byte views over a packed little-endian word. The bit
/// positions are the same on both host endiannesses because the big-endian bitfield declaration
/// is written in the opposite order, so the accessors below cover the whole C surface.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Psr(u32);

impl Psr {
    /// Negative flag (`N`, bit 31).
    pub const N: u32 = 1 << 31;
    /// Zero flag (`Z`, bit 30).
    pub const Z: u32 = 1 << 30;
    /// Carry flag (`C`, bit 29).
    pub const C: u32 = 1 << 29;
    /// Overflow flag (`V`, bit 28).
    pub const V: u32 = 1 << 28;
    /// IRQ disable (`I`, bit 7).
    pub const I: u32 = 1 << 7;
    /// FIQ disable (`F`, bit 6).
    pub const F: u32 = 1 << 6;
    /// Thumb state (`T`, bit 5).
    pub const T: u32 = 1 << 5;
    /// Mask of the five mode bits.
    pub const PRIV_MASK: u32 = 0x1F;

    /// Wraps a packed PSR word (`psr.packed`).
    #[must_use]
    pub const fn from_packed(packed: u32) -> Self {
        Self(packed)
    }

    /// The packed PSR word (`psr.packed`).
    #[must_use]
    pub const fn packed(self) -> u32 {
        self.0
    }

    /// Replaces the packed PSR word.
    pub fn set_packed(&mut self, packed: u32) {
        self.0 = packed;
    }

    /// Reads one bit.
    #[must_use]
    pub const fn bit(self, mask: u32) -> bool {
        self.0 & mask != 0
    }

    /// Writes one bit.
    pub fn set_bit(&mut self, mask: u32, value: bool) {
        if value {
            self.0 |= mask;
        } else {
            self.0 &= !mask;
        }
    }

    /// The `N` flag.
    #[must_use]
    pub const fn n(self) -> bool {
        self.bit(Self::N)
    }
    /// Sets the `N` flag.
    pub fn set_n(&mut self, value: bool) {
        self.set_bit(Self::N, value);
    }
    /// The `Z` flag.
    #[must_use]
    pub const fn z(self) -> bool {
        self.bit(Self::Z)
    }
    /// Sets the `Z` flag.
    pub fn set_z(&mut self, value: bool) {
        self.set_bit(Self::Z, value);
    }
    /// The `C` flag.
    #[must_use]
    pub const fn c(self) -> bool {
        self.bit(Self::C)
    }
    /// Sets the `C` flag.
    pub fn set_c(&mut self, value: bool) {
        self.set_bit(Self::C, value);
    }
    /// The `V` flag.
    #[must_use]
    pub const fn v(self) -> bool {
        self.bit(Self::V)
    }
    /// Sets the `V` flag.
    pub fn set_v(&mut self, value: bool) {
        self.set_bit(Self::V, value);
    }
    /// The `I` (IRQ disable) bit.
    #[must_use]
    pub const fn i(self) -> bool {
        self.bit(Self::I)
    }
    /// Sets the `I` bit.
    pub fn set_i(&mut self, value: bool) {
        self.set_bit(Self::I, value);
    }
    /// The `F` (FIQ disable) bit.
    #[must_use]
    pub const fn f(self) -> bool {
        self.bit(Self::F)
    }
    /// Sets the `F` bit.
    pub fn set_f(&mut self, value: bool) {
        self.set_bit(Self::F, value);
    }
    /// The `T` (Thumb) bit.
    #[must_use]
    pub const fn t(self) -> bool {
        self.bit(Self::T)
    }
    /// Sets the `T` bit.
    pub fn set_t(&mut self, value: bool) {
        self.set_bit(Self::T, value);
    }

    /// The five processor-mode bits (`psr.priv`).
    #[must_use]
    pub const fn priv_bits(self) -> u32 {
        self.0 & Self::PRIV_MASK
    }

    /// The five processor-mode bits as a [`PrivilegeMode`].
    #[must_use]
    pub const fn privilege_mode(self) -> PrivilegeMode {
        PrivilegeMode(self.priv_bits() as i32)
    }

    /// Replaces the five processor-mode bits (`psr.priv = value`).
    pub fn set_priv_bits(&mut self, value: u32) {
        self.0 = (self.0 & !Self::PRIV_MASK) | (value & Self::PRIV_MASK);
    }

    /// Replaces the processor mode.
    pub fn set_privilege_mode(&mut self, mode: PrivilegeMode) {
        self.set_priv_bits(mode.packed());
    }

    /// The `flags` byte (`psr.flags`, bits 24-31).
    #[must_use]
    pub const fn flags(self) -> u8 {
        (self.0 >> 24) as u8
    }

    /// Replaces the `flags` byte.
    pub fn set_flags(&mut self, flags: u8) {
        self.0 = (self.0 & 0x00FF_FFFF) | ((flags as u32) << 24);
    }

    /// The `status` byte (`psr.status`).
    #[must_use]
    pub const fn status(self) -> u8 {
        (self.0 >> 16) as u8
    }

    /// Replaces the `status` byte.
    pub fn set_status(&mut self, status: u8) {
        self.0 = (self.0 & 0xFF00_FFFF) | ((status as u32) << 16);
    }

    /// The `extension` byte (`psr.extension`).
    #[must_use]
    pub const fn extension(self) -> u8 {
        (self.0 >> 8) as u8
    }

    /// Replaces the `extension` byte.
    pub fn set_extension(&mut self, extension: u8) {
        self.0 = (self.0 & 0xFFFF_00FF) | ((extension as u32) << 8);
    }

    /// The `control` byte (`psr.control`, mode, `T`, `F` and `I`).
    #[must_use]
    pub const fn control(self) -> u8 {
        self.0 as u8
    }

    /// Replaces the `control` byte.
    pub fn set_control(&mut self, control: u8) {
        self.0 = (self.0 & 0xFFFF_FF00) | control as u32;
    }
}

impl fmt::Debug for Psr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Psr({:#010X})", self.0)
    }
}

/// The C `ARM_REGISTER_FILE`: general-purpose registers plus the current and saved PSRs.
///
/// This is the block the debugger and savestate code exposes as `struct ARMRegisterFile`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct RegisterFile {
    /// `gprs[16]`.
    pub gprs: [i32; 16],
    /// `cpsr`.
    pub cpsr: Psr,
    /// `spsr`.
    pub spsr: Psr,
}

/// The live CPU frame, mirroring the state prefix of `struct ARMCore`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct CpuState {
    /// The register file (offset 0).
    pub regs: RegisterFile,
    /// Cycles elapsed since the last event (`cycles`).
    pub cycles: i32,
    /// Cycle count at which the next event is due (`nextEvent`).
    pub next_event: i32,
    /// Whether the CPU is halted (`halted`).
    pub halted: i32,
    /// Banked registers: six banks of seven words (`bankedRegisters`).
    pub banked_registers: [[i32; 7]; 6],
    /// Banked SPSRs (`bankedSPSRs`).
    pub banked_spsrs: [i32; 6],
    /// Cached shifter operand (`shifterOperand`).
    pub shifter_operand: i32,
    /// Cached shifter carry-out (`shifterCarryOut`).
    pub shifter_carry_out: i32,
    /// Instruction prefetch slots (`prefetch`).
    pub prefetch: [u32; 2],
    /// Current instruction set (`executionMode`).
    pub execution_mode: ExecutionMode,
    /// Current processor mode (`privilegeMode`).
    pub privilege_mode: PrivilegeMode,
}

impl CpuState {
    /// The general-purpose register file.
    #[must_use]
    pub const fn regs(&self) -> &RegisterFile {
        &self.regs
    }

    /// The general-purpose register file.
    #[must_use]
    pub fn regs_mut(&mut self) -> &mut RegisterFile {
        &mut self.regs
    }

    /// The `cpu` block of a savestate.
    #[must_use]
    pub const fn savestate(&self) -> CpuSavestate {
        CpuSavestate {
            gprs: self.regs.gprs,
            cpsr: self.regs.cpsr,
            spsr: self.regs.spsr,
            cycles: self.cycles,
            next_event: self.next_event,
            banked_registers: self.banked_registers,
            banked_spsrs: self.banked_spsrs,
        }
    }

    /// Restores the `cpu` block of a savestate.
    ///
    /// The serialized block does not carry `halted`, the prefetch slots or the execution and
    /// privilege modes; those are restored by the surrounding serializer from the CPSR and the
    /// memory state, exactly as `src/gba/serialize.c` does.
    pub fn restore_savestate(&mut self, state: &CpuSavestate) {
        self.regs.gprs = state.gprs;
        self.regs.cpsr = state.cpsr;
        self.regs.spsr = state.spsr;
        self.cycles = state.cycles;
        self.next_event = state.next_event;
        self.banked_registers = state.banked_registers;
        self.banked_spsrs = state.banked_spsrs;
    }
}

/// The `cpu` block of `struct GBASerializedState`, which is part of the savestate format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct CpuSavestate {
    /// `cpu.gprs`.
    pub gprs: [i32; 16],
    /// `cpu.cpsr`.
    pub cpsr: Psr,
    /// `cpu.spsr`.
    pub spsr: Psr,
    /// `cpu.cycles`.
    pub cycles: i32,
    /// `cpu.nextEvent`.
    pub next_event: i32,
    /// `cpu.bankedRegisters`.
    pub banked_registers: [[i32; 7]; 6],
    /// `cpu.bankedSPSRs`.
    pub banked_spsrs: [i32; 6],
}

/// The memory callback table the ARM core reaches through `struct ARMMemory`.
///
/// `activeRegion` in C is a raw pointer into the active memory block. Here the host resolves it
/// itself: [`Memory::set_active_region`] is told the address the core is about to fetch from and
/// the `load_active32`/`load_active16` methods return the prefetch word from that region, after
/// the core masks the address with [`Memory::active_mask`]. This is the only place the C code
/// bypasses the `load*` callbacks.
pub trait Memory {
    /// `load32(cpu, address, cycleCounter)`.
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// `load16(cpu, address, cycleCounter)`.
    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// `load8(cpu, address, cycleCounter)`.
    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// `store32(cpu, address, value, cycleCounter)`.
    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>);
    /// `store16(cpu, address, value, cycleCounter)`.
    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>);
    /// `store8(cpu, address, value, cycleCounter)`.
    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>);
    /// `loadMultiple(cpu, baseAddress, mask, direction, cycleCounter)`.
    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32;
    /// `storeMultiple(cpu, baseAddress, mask, direction, cycleCounter)`.
    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    );

    /// `activeMask`.
    fn active_mask(&self) -> u32;
    /// `activeSeqCycles32`.
    fn active_seq_cycles32(&self) -> u32;
    /// `activeSeqCycles16`.
    fn active_seq_cycles16(&self) -> u32;
    /// `activeNonseqCycles32`.
    fn active_nonseq_cycles32(&self) -> u32;
    /// `activeNonseqCycles16`.
    fn active_nonseq_cycles16(&self) -> u32;

    /// `setActiveRegion(cpu, address)`.
    fn set_active_region(&mut self, address: u32);
    /// Reads the word at `address & active_mask` from the active region (`LOAD_32` over
    /// `activeRegion`).
    fn load_active32(&mut self, address: u32) -> u32;
    /// Reads the halfword at `address & active_mask` from the active region (`LOAD_16` over
    /// `activeRegion`).
    fn load_active16(&mut self, address: u32) -> u32;

    /// Applies the `activeMask` bit 1 update done by `_ARMSetMode` (`false` clears it for ARM,
    /// `true` sets it for Thumb).
    fn set_thumb_mode(&mut self, thumb: bool);

    /// `stall(cpu, wait)`.
    fn stall(&mut self, wait: i32) -> i32;
    /// `accessSource`.
    fn access_source(&self) -> AccessSource;
    /// Replaces `accessSource`.
    fn set_access_source(&mut self, source: AccessSource);
}

/// The `struct ARMInterruptHandler` callbacks used by the CPU frame.
///
/// Every method defaults to doing nothing so tests and hosts only implement the callbacks they
/// observe.
pub trait InterruptHandler {
    /// `reset(cpu)`.
    fn reset(&mut self, _cpu: &mut CpuState) {}
    /// `processEvents(cpu)`.
    fn process_events(&mut self, _cpu: &mut CpuState) {}
    /// `swi16(cpu, immediate)`.
    fn swi16(&mut self, _cpu: &mut CpuState, _immediate: i32) {}
    /// `swi32(cpu, immediate)`.
    fn swi32(&mut self, _cpu: &mut CpuState, _immediate: i32) {}
    /// `hitIllegal(cpu, opcode)`.
    fn hit_illegal(&mut self, _cpu: &mut CpuState, _opcode: u32) {}
    /// `bkpt16(cpu, immediate)`.
    fn bkpt16(&mut self, _cpu: &mut CpuState, _immediate: i32) {}
    /// `bkpt32(cpu, immediate)`.
    fn bkpt32(&mut self, _cpu: &mut CpuState, _immediate: i32) {}
    /// `readCPSR(cpu)`.
    fn read_cpsr(&mut self, _cpu: &mut CpuState) {}
    /// `hitStub(cpu, opcode)`.
    fn hit_stub(&mut self, _cpu: &mut CpuState, _opcode: u32) {}
}

/// One `struct mCPUComponent` slot.
pub trait CpuComponent {
    /// The component ID (`mCPUComponent::id`).
    fn id(&self) -> u32;
    /// `init(cpu, component)`.
    fn init(&mut self, cpu: &mut CpuState);
    /// `deinit(component)`.
    fn deinit(&mut self);
}

/// The condition code lookup table from `arm.c`.
///
/// Bit `f` is set when a condition is true with the `f` nibble of the flags byte
/// (`V C Z N`, bit 0 = `V`).
const CONDITION_LUT: [u16; 16] = [
    0xF0F0, // EQ [-Z--]
    0x0F0F, // NE [-z--]
    0xCCCC, // CS [--C-]
    0x3333, // CC [--c-]
    0xFF00, // MI [N---]
    0x00FF, // PL [n---]
    0xAAAA, // VS [---V]
    0x5555, // VC [---v]
    0x0C0C, // HI [-zC-]
    0xF3F3, // LS [-Z--] || [--c-]
    0xAA55, // GE [N--V] || [n--v]
    0x55AA, // LT [N--v] || [n--V]
    0x0A05, // GT [Nz-V] || [nz-v]
    0xF5FA, // LE [-Z--] || [Nz-v] || [nz-V]
    0xFFFF, // AL [----]
    0x0000, // NV
];

/// The ARM CPU frame.
///
/// Construct with [`Arm::new`], optionally call [`Arm::set_components`], then [`Arm::init`] and
/// [`Arm::reset`].
pub struct Arm {
    /// The ABI/savestate-compatible CPU state.
    pub state: CpuState,
    /// The memory callback seam (`struct ARMMemory`).
    pub memory: Box<dyn Memory>,
    /// The interrupt callback seam (`struct ARMInterruptHandler`).
    pub irq: Box<dyn InterruptHandler>,
    /// `master` component.
    pub master: Option<Box<dyn CpuComponent>>,
    /// `components[0..numComponents]`.
    pub components: Vec<Box<dyn CpuComponent>>,
}

impl Arm {
    /// Creates a zeroed CPU frame with the given memory and interrupt seams.
    #[must_use]
    pub fn new(memory: impl Memory + 'static, irq: impl InterruptHandler + 'static) -> Self {
        Self {
            state: CpuState::default(),
            memory: Box::new(memory),
            irq: Box::new(irq),
            master: None,
            components: Vec::new(),
        }
    }

    /// The memory seam.
    #[must_use]
    pub fn memory(&self) -> &dyn Memory {
        &*self.memory
    }

    /// The memory seam.
    #[must_use]
    pub fn memory_mut(&mut self) -> &mut dyn Memory {
        &mut *self.memory
    }

    /// `ARMSetComponents`.
    pub fn set_components(
        &mut self,
        master: Box<dyn CpuComponent>,
        components: Vec<Box<dyn CpuComponent>>,
    ) {
        self.master = Some(master);
        self.components = components;
    }

    /// `ARMInit`: clears nothing but fills the component slots (`cp` has no safe counterpart in
    /// this frame) and calls the master and component initializers in order.
    pub fn init(&mut self) {
        if let Some(master) = &mut self.master {
            master.init(&mut self.state);
        }
        for component in &mut self.components {
            component.init(&mut self.state);
        }
    }

    /// `ARMDeinit`.
    pub fn deinit(&mut self) {
        if let Some(master) = &mut self.master {
            master.deinit();
        }
        for component in &mut self.components {
            component.deinit();
        }
    }

    /// `ARMHotplugAttach`.
    pub fn hotplug_attach(&mut self, slot: usize) {
        if let Some(component) = self.components.get_mut(slot) {
            component.init(&mut self.state);
        }
    }

    /// `ARMHotplugDetach`.
    pub fn hotplug_detach(&mut self, slot: usize) {
        if let Some(component) = self.components.get_mut(slot) {
            component.deinit();
        }
    }

    /// `ARMReset`.
    pub fn reset(&mut self) {
        self.state.regs.gprs = [0; 16];
        self.state.banked_registers = [[0; 7]; 6];
        self.state.banked_spsrs = [0; 6];

        self.state.privilege_mode = PrivilegeMode::SYSTEM;
        self.state.regs.cpsr = Psr::from_packed(PrivilegeMode::SYSTEM.packed());
        self.state.regs.spsr = Psr::default();

        self.state.shifter_operand = 0;
        self.state.shifter_carry_out = 0;

        self.state.execution_mode = ExecutionMode::Thumb;
        self.set_mode(ExecutionMode::Arm);
        let _ = self.arm_write_pc();

        self.state.cycles = 0;
        self.state.next_event = 0;
        self.state.halted = 0;

        self.irq.reset(&mut self.state);
    }

    /// `ARMSetPrivilegeMode`.
    ///
    /// Switching between two modes that share a bank only updates `privilegeMode`. Entering or
    /// leaving FIQ also swaps `r8`-`r12` through bank 0, exactly like the C original.
    pub fn set_privilege_mode(&mut self, mode: PrivilegeMode) {
        if mode == self.state.privilege_mode {
            return;
        }

        let new_bank = select_bank(mode);
        let old_bank = select_bank(self.state.privilege_mode);
        if new_bank != old_bank {
            let state = &mut self.state;

            if mode == PrivilegeMode::FIQ || state.privilege_mode == PrivilegeMode::FIQ {
                let old_fiq_bank = usize::from(old_bank == RegisterBank::Fiq);
                let new_fiq_bank = usize::from(new_bank == RegisterBank::Fiq);
                for (slot, reg) in (2..7).zip(8..13) {
                    state.banked_registers[old_fiq_bank][slot] = state.regs.gprs[reg];
                }
                for (slot, reg) in (2..7).zip(8..13) {
                    state.regs.gprs[reg] = state.banked_registers[new_fiq_bank][slot];
                }
            }

            let old = old_bank as usize;
            let new = new_bank as usize;
            state.banked_registers[old][0] = state.regs.gprs[ARM_SP];
            state.banked_registers[old][1] = state.regs.gprs[ARM_LR];
            state.regs.gprs[ARM_SP] = state.banked_registers[new][0];
            state.regs.gprs[ARM_LR] = state.banked_registers[new][1];

            state.banked_spsrs[old] = state.regs.spsr.packed() as i32;
            state.regs.spsr = Psr::from_packed(state.banked_spsrs[new] as u32);
        }
        self.state.privilege_mode = mode;
    }

    /// `_ARMSetMode`.
    pub fn set_mode(&mut self, mode: ExecutionMode) {
        if mode == self.state.execution_mode {
            return;
        }

        self.state.execution_mode = mode;
        match mode {
            ExecutionMode::Arm => {
                self.state.regs.cpsr.set_t(false);
                self.memory.set_thumb_mode(false);
            }
            ExecutionMode::Thumb => {
                self.state.regs.cpsr.set_t(true);
                self.memory.set_thumb_mode(true);
            }
        }
        self.state.next_event = self.state.cycles;
    }

    /// `_ARMInstructionLength`: derived from CPSR `T`, not from `executionMode`.
    #[must_use]
    pub const fn instruction_length(&self) -> u32 {
        if self.state.regs.cpsr.t() {
            WORD_SIZE_THUMB
        } else {
            WORD_SIZE_ARM
        }
    }

    /// `_ARMPCAddress`: the address of the instruction being executed.
    #[must_use]
    pub fn pc_address(&self) -> u32 {
        (self.state.regs.gprs[ARM_PC] as u32)
            .wrapping_sub(self.instruction_length().wrapping_mul(2))
    }

    /// `ARM_PREFETCH_CYCLES`: `1 + activeSeqCycles32`.
    #[must_use]
    pub fn prefetch_cycles(&self) -> i32 {
        (1i32).wrapping_add(self.memory.active_seq_cycles32() as i32)
    }

    /// Adds the memory stall for a multi-cycle instruction (`cpu->memory.stall(cpu, wait)`).
    pub fn stall(&mut self, wait: i32) -> i32 {
        self.memory.stall(wait)
    }

    /// `ARMWritePC`.
    #[must_use]
    pub fn arm_write_pc(&mut self) -> i32 {
        let mut pc = (self.state.regs.gprs[ARM_PC] as u32) & !(WORD_SIZE_THUMB - 1);
        self.memory.set_active_region(pc);
        let mask = self.memory.active_mask();
        self.state.prefetch[0] = self.memory.load_active32(pc & mask);
        pc = pc.wrapping_add(WORD_SIZE_ARM);
        self.state.prefetch[1] = self.memory.load_active32(pc & mask);
        self.state.regs.gprs[ARM_PC] = pc as i32;
        (2i32)
            .wrapping_add(self.memory.active_nonseq_cycles32() as i32)
            .wrapping_add(self.memory.active_seq_cycles32() as i32)
    }

    /// `ThumbWritePC`.
    #[must_use]
    pub fn thumb_write_pc(&mut self) -> i32 {
        let mut pc = (self.state.regs.gprs[ARM_PC] as u32) & !(WORD_SIZE_THUMB - 1);
        self.memory.set_active_region(pc);
        let mask = self.memory.active_mask();
        self.state.prefetch[0] = self.memory.load_active16(pc & mask);
        pc = pc.wrapping_add(WORD_SIZE_THUMB);
        self.state.prefetch[1] = self.memory.load_active16(pc & mask);
        self.state.regs.gprs[ARM_PC] = pc as i32;
        (2i32)
            .wrapping_add(self.memory.active_nonseq_cycles16() as i32)
            .wrapping_add(self.memory.active_seq_cycles16() as i32)
    }

    /// `_ARMReadCPSR`.
    pub fn read_cpsr(&mut self) {
        let mode = ExecutionMode::from_thumb(self.state.regs.cpsr.t());
        self.set_mode(mode);
        let privilege = self.state.regs.cpsr.privilege_mode();
        self.set_privilege_mode(privilege);
        self.irq.read_cpsr(&mut self.state);
    }

    /// `ARMRaiseIRQ`.
    pub fn raise_irq(&mut self) {
        if self.state.regs.cpsr.i() {
            return;
        }

        let cpsr = self.state.regs.cpsr;
        let instruction_width = self.execution_width();
        self.set_privilege_mode(PrivilegeMode::IRQ);
        self.state.regs.cpsr.set_privilege_mode(PrivilegeMode::IRQ);
        self.state.regs.gprs[ARM_LR] = self.state.regs.gprs[ARM_PC]
            .wrapping_sub(instruction_width)
            .wrapping_add(WORD_SIZE_ARM as i32);
        self.state.regs.gprs[ARM_PC] = BASE_IRQ as i32;
        self.set_mode(ExecutionMode::Arm);
        let cycles = self.arm_write_pc();
        self.state.cycles = self.state.cycles.wrapping_add(cycles);
        self.state.regs.spsr = cpsr;
        self.state.regs.cpsr.set_i(true);
        self.state.halted = 0;
    }

    /// `ARMRaiseSWI`.
    pub fn raise_swi(&mut self) {
        let cpsr = self.state.regs.cpsr;
        let instruction_width = self.execution_width();
        self.set_privilege_mode(PrivilegeMode::SUPERVISOR);
        self.state
            .regs
            .cpsr
            .set_privilege_mode(PrivilegeMode::SUPERVISOR);
        self.state.regs.gprs[ARM_LR] = self.state.regs.gprs[ARM_PC].wrapping_sub(instruction_width);
        self.state.regs.gprs[ARM_PC] = BASE_SWI as i32;
        self.set_mode(ExecutionMode::Arm);
        let cycles = self.arm_write_pc();
        self.state.cycles = self.state.cycles.wrapping_add(cycles);
        self.state.regs.spsr = cpsr;
        self.state.regs.cpsr.set_i(true);
    }

    /// `ARMRaiseUndefined`.
    pub fn raise_undefined(&mut self) {
        let cpsr = self.state.regs.cpsr;
        let instruction_width = self.execution_width();
        self.set_privilege_mode(PrivilegeMode::UNDEFINED);
        self.state
            .regs
            .cpsr
            .set_privilege_mode(PrivilegeMode::UNDEFINED);
        self.state.regs.gprs[ARM_LR] = self.state.regs.gprs[ARM_PC].wrapping_sub(instruction_width);
        self.state.regs.gprs[ARM_PC] = BASE_UNDEF as i32;
        self.set_mode(ExecutionMode::Arm);
        let cycles = self.arm_write_pc();
        self.state.cycles = self.state.cycles.wrapping_add(cycles);
        self.state.regs.spsr = cpsr;
        self.state.regs.cpsr.set_i(true);
    }

    /// The current instruction width taken from `executionMode`, as the exception entry code
    /// does (it deliberately does not consult CPSR `T`).
    const fn execution_width(&self) -> i32 {
        match self.state.execution_mode {
            ExecutionMode::Thumb => WORD_SIZE_THUMB as i32,
            ExecutionMode::Arm => WORD_SIZE_ARM as i32,
        }
    }

    /// Tests an ARM condition code (`ARMTestCondition`).
    #[must_use]
    pub fn test_condition(&self, condition: u32) -> bool {
        match condition {
            0x0 => self.state.regs.cpsr.z(),
            0x1 => !self.state.regs.cpsr.z(),
            0x2 => self.state.regs.cpsr.c(),
            0x3 => !self.state.regs.cpsr.c(),
            0x4 => self.state.regs.cpsr.n(),
            0x5 => !self.state.regs.cpsr.n(),
            0x6 => self.state.regs.cpsr.v(),
            0x7 => !self.state.regs.cpsr.v(),
            0x8 => self.state.regs.cpsr.c() && !self.state.regs.cpsr.z(),
            0x9 => !self.state.regs.cpsr.c() || self.state.regs.cpsr.z(),
            0xA => self.state.regs.cpsr.n() == self.state.regs.cpsr.v(),
            0xB => self.state.regs.cpsr.n() != self.state.regs.cpsr.v(),
            0xC => {
                !self.state.regs.cpsr.z() && self.state.regs.cpsr.n() == self.state.regs.cpsr.v()
            }
            0xD => self.state.regs.cpsr.z() || self.state.regs.cpsr.n() != self.state.regs.cpsr.v(),
            _ => true,
        }
    }

    /// `ARMStep`: fetches the next ARM instruction and dispatches it when its condition passes.
    ///
    /// `execute` receives the opcode, as `_armTable[...]` would.
    pub fn arm_step(&mut self, execute: &mut dyn FnMut(&mut Arm, u32)) {
        let opcode = self.state.prefetch[0];
        self.state.prefetch[0] = self.state.prefetch[1];
        self.state.regs.gprs[ARM_PC] =
            self.state.regs.gprs[ARM_PC].wrapping_add(WORD_SIZE_ARM as i32);
        let address = (self.state.regs.gprs[ARM_PC] as u32) & self.memory.active_mask();
        self.state.prefetch[1] = self.memory.load_active32(address);

        let condition = opcode >> 28;
        if condition != 0xE {
            let flags = (self.state.regs.cpsr.flags() >> 4) as u32;
            if CONDITION_LUT[condition as usize] & (1u16 << flags) == 0 {
                self.state.cycles = self.state.cycles.wrapping_add(self.prefetch_cycles());
                return;
            }
        }
        execute(self, opcode);
    }

    /// `ThumbStep`: fetches the next Thumb instruction and dispatches it.
    pub fn thumb_step(&mut self, execute: &mut dyn FnMut(&mut Arm, u32)) {
        let opcode = self.state.prefetch[0];
        self.state.prefetch[0] = self.state.prefetch[1];
        self.state.regs.gprs[ARM_PC] =
            self.state.regs.gprs[ARM_PC].wrapping_add(WORD_SIZE_THUMB as i32);
        let address = (self.state.regs.gprs[ARM_PC] as u32) & self.memory.active_mask();
        self.state.prefetch[1] = self.memory.load_active16(address);
        execute(self, opcode);
    }

    /// `ARMRun`.
    pub fn run(&mut self, execute: &mut dyn FnMut(&mut Arm, u32)) {
        while self.state.cycles >= self.state.next_event {
            self.irq.process_events(&mut self.state);
        }
        match self.state.execution_mode {
            ExecutionMode::Thumb => self.thumb_step(execute),
            ExecutionMode::Arm => self.arm_step(execute),
        }
        while self.state.cycles >= self.state.next_event {
            self.irq.process_events(&mut self.state);
        }
    }

    /// `ARMRunLoop`.
    pub fn run_loop(&mut self, execute: &mut dyn FnMut(&mut Arm, u32)) {
        match self.state.execution_mode {
            ExecutionMode::Thumb => {
                while self.state.cycles < self.state.next_event {
                    self.thumb_step(execute);
                }
            }
            ExecutionMode::Arm => {
                while self.state.cycles < self.state.next_event {
                    self.arm_step(execute);
                }
            }
        }
        self.irq.process_events(&mut self.state);
    }

    /// `ARMRunFake`: rewinds the PC and injects an opcode into the prefetch slots.
    pub fn run_fake(&mut self, opcode: u32) {
        let width = match self.state.execution_mode {
            ExecutionMode::Arm => WORD_SIZE_ARM as i32,
            ExecutionMode::Thumb => WORD_SIZE_THUMB as i32,
        };
        self.state.regs.gprs[ARM_PC] = self.state.regs.gprs[ARM_PC].wrapping_sub(width);
        self.state.prefetch[1] = self.state.prefetch[0];
        self.state.prefetch[0] = opcode;
    }
}
