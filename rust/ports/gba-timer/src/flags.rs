//! `GBATimerFlags` from `include/mgba/internal/gba/timer.h`.
//!
//! The C flag word stores the prescaler in bits 0-3, count-up in bit 4, IRQ in bit 5 and enable
//! in bit 6. Keeping the same layout lets the differential tests compare raw flag words.

/// Timer control flags (`GBATimerFlags`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags(u32);

impl Flags {
    const PRESCALE_MASK: u32 = 0xF;
    const COUNT_UP: u32 = 1 << 4;
    const DO_IRQ: u32 = 1 << 5;
    const ENABLE: u32 = 1 << 6;

    /// Prescaler shift (0, 6, 8 or 10 for an enabled timer).
    #[must_use]
    pub const fn prescale_bits(self) -> u32 {
        self.0 & Self::PRESCALE_MASK
    }

    /// Whether the timer counts on the previous timer's overflow instead of its own prescaler.
    #[must_use]
    pub const fn count_up(self) -> bool {
        self.0 & Self::COUNT_UP != 0
    }

    /// Whether an overflow raises the timer's interrupt.
    #[must_use]
    pub const fn do_irq(self) -> bool {
        self.0 & Self::DO_IRQ != 0
    }

    /// Whether the timer is running.
    #[must_use]
    pub const fn enable(self) -> bool {
        self.0 & Self::ENABLE != 0
    }

    /// Raw `GBATimerFlags` word.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Replaces the prescaler field, preserving every other bit (the C
    /// `GBATimerFlagsSetPrescaleBits`).
    #[must_use]
    pub(crate) const fn with_prescale_bits(mut self, bits: u32) -> Self {
        self.0 = (self.0 & !Self::PRESCALE_MASK) | (bits & Self::PRESCALE_MASK);
        self
    }

    /// Sets the count-up bit (`GBATimerFlagsTestFillCountUp`).
    #[must_use]
    pub(crate) const fn with_count_up(mut self, on: bool) -> Self {
        self.0 = if on {
            self.0 | Self::COUNT_UP
        } else {
            self.0 & !Self::COUNT_UP
        };
        self
    }

    /// Sets the IRQ bit (`GBATimerFlagsTestFillDoIrq`).
    #[must_use]
    pub(crate) const fn with_do_irq(mut self, on: bool) -> Self {
        self.0 = if on {
            self.0 | Self::DO_IRQ
        } else {
            self.0 & !Self::DO_IRQ
        };
        self
    }

    /// Sets the enable bit (`GBATimerFlagsTestFillEnable`).
    #[must_use]
    pub(crate) const fn with_enable(mut self, on: bool) -> Self {
        self.0 = if on {
            self.0 | Self::ENABLE
        } else {
            self.0 & !Self::ENABLE
        };
        self
    }
}
