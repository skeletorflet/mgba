//! CPU state types, mirroring `include/mgba/internal/sm83/sm83.h`.

/// Execution state values from `enum SM83ExecutionState`.
///
/// The C core increments this value with `++executionState` while an event is being processed,
/// producing transient values that are not named by the enum, so this is a transparent newtype
/// rather than a closed Rust enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct ExecutionState(pub u8);

impl ExecutionState {
    /// `SM83_CORE_FETCH`.
    pub const FETCH: Self = Self(3);
    /// `SM83_CORE_IDLE_0`.
    pub const IDLE_0: Self = Self(0);
    /// `SM83_CORE_IDLE_1`.
    pub const IDLE_1: Self = Self(1);
    /// `SM83_CORE_EXECUTE`.
    pub const EXECUTE: Self = Self(2);
    /// `SM83_CORE_MEMORY_LOAD`.
    pub const MEMORY_LOAD: Self = Self(7);
    /// `SM83_CORE_MEMORY_STORE`.
    pub const MEMORY_STORE: Self = Self(11);
    /// `SM83_CORE_READ_PC`.
    pub const READ_PC: Self = Self(15);
    /// `SM83_CORE_STALL`.
    pub const STALL: Self = Self(19);
    /// `SM83_CORE_OP2`.
    pub const OP2: Self = Self(23);
    /// `SM83_CORE_HALT_BUG`.
    pub const HALT_BUG: Self = Self(27);
}

impl Default for ExecutionState {
    fn default() -> Self {
        Self::FETCH
    }
}

/// The flag register, stored with the C bit layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Flags(pub u8);

impl Flags {
    /// Zero flag mask (`z`, bit 7).
    pub const Z: u8 = 0x80;
    /// Subtract flag mask (`n`, bit 6).
    pub const N: u8 = 0x40;
    /// Half-carry flag mask (`h`, bit 5).
    pub const H: u8 = 0x20;
    /// Carry flag mask (`c`, bit 4).
    pub const C: u8 = 0x10;

    /// The packed flag byte.
    #[must_use]
    pub const fn packed(self) -> u8 {
        self.0
    }

    /// Builds a flag byte.
    #[must_use]
    pub const fn from_packed(packed: u8) -> Self {
        Self(packed)
    }

    /// `z`.
    #[must_use]
    pub const fn z(self) -> bool {
        self.0 & Self::Z != 0
    }

    /// `n`.
    #[must_use]
    pub const fn n(self) -> bool {
        self.0 & Self::N != 0
    }

    /// `h`.
    #[must_use]
    pub const fn h(self) -> bool {
        self.0 & Self::H != 0
    }

    /// `c`.
    #[must_use]
    pub const fn c(self) -> bool {
        self.0 & Self::C != 0
    }

    /// Sets `z`.
    pub fn set_z(&mut self, value: bool) {
        if value {
            self.0 |= Self::Z;
        } else {
            self.0 &= !Self::Z;
        }
    }

    /// Sets `n`.
    pub fn set_n(&mut self, value: bool) {
        if value {
            self.0 |= Self::N;
        } else {
            self.0 &= !Self::N;
        }
    }

    /// Sets `h`.
    pub fn set_h(&mut self, value: bool) {
        if value {
            self.0 |= Self::H;
        } else {
            self.0 &= !Self::H;
        }
    }

    /// Sets `c`.
    pub fn set_c(&mut self, value: bool) {
        if value {
            self.0 |= Self::C;
        } else {
            self.0 &= !Self::C;
        }
    }
}

/// The register file, laid out like `struct SM83RegisterFile`.
///
/// The byte order matches the little-endian C union: `f` then `a` for `AF`, `c` then `b` for
/// `BC`, and so on. The pair accessors write the low byte first, as `cpu->bc = value` does in C.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct RegisterFile {
    /// `f` (low byte of `AF`).
    pub f: Flags,
    /// `a` (high byte of `AF`).
    pub a: u8,
    /// `c` (low byte of `BC`).
    pub c: u8,
    /// `b` (high byte of `BC`).
    pub b: u8,
    /// `e` (low byte of `DE`).
    pub e: u8,
    /// `d` (high byte of `DE`).
    pub d: u8,
    /// `l` (low byte of `HL`).
    pub l: u8,
    /// `h` (high byte of `HL`).
    pub h: u8,
    /// `sp`.
    pub sp: u16,
    /// `pc`.
    pub pc: u16,
}

impl RegisterFile {
    /// `af`.
    #[must_use]
    pub const fn af(self) -> u16 {
        u16::from_be_bytes([self.a, self.f.0])
    }

    /// Writes `af`.
    pub fn set_af(&mut self, value: u16) {
        let [a, f] = value.to_be_bytes();
        self.a = a;
        self.f = Flags(f);
    }

    /// `bc`.
    #[must_use]
    pub const fn bc(self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }

    /// Writes `bc`.
    pub fn set_bc(&mut self, value: u16) {
        let [b, c] = value.to_be_bytes();
        self.b = b;
        self.c = c;
    }

    /// `de`.
    #[must_use]
    pub const fn de(self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }

    /// Writes `de`.
    pub fn set_de(&mut self, value: u16) {
        let [d, e] = value.to_be_bytes();
        self.d = d;
        self.e = e;
    }

    /// `hl`.
    #[must_use]
    pub const fn hl(self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }

    /// Writes `hl`.
    pub fn set_hl(&mut self, value: u16) {
        let [h, l] = value.to_be_bytes();
        self.h = h;
        self.l = l;
    }
}

/// The live CPU frame state, mirroring the observable part of `struct SM83Core`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct CpuState {
    /// The register file.
    pub regs: RegisterFile,
    /// `index` (the address or scratch register the pipeline is using).
    pub index: u16,
    /// `tMultiplier`.
    pub t_multiplier: i32,
    /// `cycles`.
    pub cycles: i32,
    /// `nextEvent`.
    pub next_event: i32,
    /// `executionState`.
    pub execution_state: ExecutionState,
    /// `halted`.
    pub halted: bool,
    /// `bus`.
    pub bus: u8,
    /// `condition`.
    pub condition: bool,
    /// `irqPending`.
    pub irq_pending: bool,
}

impl Default for CpuState {
    fn default() -> Self {
        Self {
            regs: RegisterFile::default(),
            index: 0,
            t_multiplier: 2,
            cycles: 0,
            next_event: 0,
            execution_state: ExecutionState::FETCH,
            halted: false,
            bus: 0,
            condition: false,
            irq_pending: false,
        }
    }
}

impl CpuState {
    /// `af` as a pair.
    #[must_use]
    pub const fn af(&self) -> u16 {
        self.regs.af()
    }

    /// Writes `af`.
    pub fn set_af(&mut self, value: u16) {
        self.regs.set_af(value);
    }

    /// `bc` as a pair.
    #[must_use]
    pub const fn bc(&self) -> u16 {
        self.regs.bc()
    }

    /// Writes `bc`.
    pub fn set_bc(&mut self, value: u16) {
        self.regs.set_bc(value);
    }

    /// `de` as a pair.
    #[must_use]
    pub const fn de(&self) -> u16 {
        self.regs.de()
    }

    /// Writes `de`.
    pub fn set_de(&mut self, value: u16) {
        self.regs.set_de(value);
    }

    /// `hl` as a pair.
    #[must_use]
    pub const fn hl(&self) -> u16 {
        self.regs.hl()
    }

    /// Writes `hl`.
    pub fn set_hl(&mut self, value: u16) {
        self.regs.set_hl(value);
    }
}
