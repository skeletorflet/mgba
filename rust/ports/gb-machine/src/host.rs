//! Host-trait implementations wiring the units to [`GbSystem`](crate::system::GbSystem).
//!
//! These are the `struct GB*` dereferences of `src/gb/gb.c` and the unit C files. Every method
//! maps to the field or callback the C code reads, so the units keep their exact call sites.

use gb_audio::{Audio, AudioHost, AudioStyle, StereoSample};
use gb_io::{Io, IoHost};
use gb_mbc::{CameraImage, MbcHost, MbcState, MbcType as MbcMapper};
use gb_memory::{
    GB_SIZE_IO, GB_SIZE_VRAM_BANK0, MbcType as MemoryMbcType, MemoryAccessSource, MemoryHost,
};
use gb_peripherals::sio::SioHost;
use gb_peripherals::timer::{Timer, TimerHost};
use gb_video::{GbModel as VideoModel, VideoHost, VideoRenderer};

use crate::system::{GB_AUDIO_AGB, GB_AUDIO_CGB, GB_AUDIO_DMG, GbSystem, model_video};

/* ---- MemoryHost ---- */

impl MemoryHost for GbSystem {
    fn model(&self) -> gb_memory::GbModel {
        self.model
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn cpu_pc(&self) -> u16 {
        self.cpu.regs.pc
    }

    fn t_multiplier(&self) -> i32 {
        self.cpu.t_multiplier
    }

    fn rom_size(&self) -> usize {
        self.rom_size
    }

    fn read_rom_base(&self, offset: usize) -> u8 {
        if let Some(bios) = &self.bios {
            bios.get(offset).copied().unwrap_or(0)
        } else {
            let index = self.mbc.rom_bank0_offset.unwrap_or(0) + offset;
            self.rom.get(index).copied().unwrap_or(0)
        }
    }

    fn read_rom_bank(&self, offset: usize) -> u8 {
        let index = self.mbc.rom_bank_offset.unwrap_or(0) + offset;
        if self.mbc.rom_bank_in_sram {
            self.sram.get(index).copied().unwrap_or(0)
        } else {
            self.rom.get(index).copied().unwrap_or(0)
        }
    }

    fn read_rom_bank1(&self, offset: usize) -> u8 {
        let index = self.mbc.rom_bank1_offset.unwrap_or(0) + offset;
        if self.mbc.rom_bank1_in_sram {
            self.sram.get(index).copied().unwrap_or(0)
        } else {
            self.rom.get(index).copied().unwrap_or(0)
        }
    }

    fn read_rom(&self, offset: usize) -> u8 {
        self.rom.get(offset).copied().unwrap_or(0)
    }

    fn make_rom_writable(&mut self) {}

    fn patch_rom_base(&mut self, offset: usize, value: u8) -> u8 {
        if let Some(bios) = &mut self.bios {
            let old = bios.get(offset).copied().unwrap_or(0);
            if offset < bios.len() {
                bios[offset] = value;
            }
            old
        } else {
            let index = self.mbc.rom_bank0_offset.unwrap_or(0) + offset;
            let old = self.rom.get(index).copied().unwrap_or(0);
            if index < self.rom.len() {
                self.rom[index] = value;
            }
            old
        }
    }

    fn patch_rom_bank(&mut self, offset: usize, value: u8) -> u8 {
        let index = self.mbc.rom_bank_offset.unwrap_or(0) + offset;
        if self.mbc.rom_bank_in_sram {
            let old = self.sram.get(index).copied().unwrap_or(0);
            if index < self.sram.len() {
                self.sram[index] = value;
            }
            old
        } else {
            let old = self.rom.get(index).copied().unwrap_or(0);
            if index < self.rom.len() {
                self.rom[index] = value;
            }
            old
        }
    }

    fn patch_rom(&mut self, offset: usize, value: u8) -> u8 {
        let old = self.rom.get(offset).copied().unwrap_or(0);
        if offset < self.rom.len() {
            self.rom[offset] = value;
        }
        old
    }

    fn mbc_type(&self) -> MemoryMbcType {
        MemoryMbcType(self.mbc.mbc_type as i32)
    }

    fn mbc_read_bank0(&self) -> bool {
        self.mbc.mbc_read_bank0
    }

    fn mbc_read_bank1(&self) -> bool {
        self.mbc.mbc_read_bank1
    }

    fn mbc_read_high(&self) -> bool {
        self.mbc.mbc_read_high
    }

    fn mbc_write_high(&self) -> bool {
        self.mbc.mbc_write_high
    }

    fn has_mbc_read(&self) -> bool {
        matches!(
            self.mbc.mbc_type,
            MbcMapper::Mbc2
                | MbcMapper::Mbc6
                | MbcMapper::Mbc7
                | MbcMapper::PocketCam
                | MbcMapper::Tama5
                | MbcMapper::HuC3
                | MbcMapper::UnlPkjd
                | MbcMapper::UnlBbd
                | MbcMapper::UnlHitek
                | MbcMapper::UnlGgb81
                | MbcMapper::UnlSachenMmc1
                | MbcMapper::UnlSachenMmc2
                | MbcMapper::UnlSintax
        )
    }

    fn nt_new_split(&self) -> bool {
        matches!(&self.mbc.state, MbcState::NtNew(state) if state.split_mode)
    }

    fn cart_bus_decay(&self) -> i32 {
        self.mbc.cart_bus_decay
    }

    fn current_bank(&self) -> i32 {
        self.mbc.current_bank
    }

    fn mbc_read(&mut self, address: u16) -> u8 {
        let mut mbc = self.mbc;
        let value = mbc.read(self, address);
        self.mbc = mbc;
        value
    }

    fn mbc_write(&mut self, address: u16, value: u8) {
        let mut mbc = self.mbc;
        mbc.write(self, address, value);
        self.mbc = mbc;
    }

    fn mbc_reset(&mut self) {
        let mut mbc = self.mbc;
        mbc.reset(self);
        self.mbc = mbc;
    }

    fn sram_size(&self) -> usize {
        self.sram.len()
    }

    fn sram_access(&self) -> bool {
        self.mbc.sram_access
    }

    fn direct_sram_access(&self) -> bool {
        self.mbc.direct_sram_access
    }

    fn sram_current_bank(&self) -> i32 {
        self.mbc.sram_current_bank
    }

    fn read_sram_bank(&self, offset: usize) -> u8 {
        self.sram
            .get(self.mbc.sram_bank_offset.unwrap_or(0) + offset)
            .copied()
            .unwrap_or(0)
    }

    fn write_sram_bank(&mut self, offset: usize, value: u8) {
        let index = self.mbc.sram_bank_offset.unwrap_or(0) + offset;
        if index < self.sram.len() {
            self.sram[index] = value;
        }
    }

    fn read_sram(&self, offset: usize) -> u8 {
        self.sram.get(offset).copied().unwrap_or(0)
    }

    fn mark_sram_dirty(&mut self) {
        self.sram_dirty |= 1;
    }

    fn rtc_access(&self) -> bool {
        self.mbc.rtc_access
    }

    fn read_rtc(&self, register: usize) -> u8 {
        self.mbc.rtc_regs.get(register).copied().unwrap_or(0)
    }

    fn write_rtc(&mut self, register: usize, value: u8) {
        if let Some(reg) = self.mbc.rtc_regs.get_mut(register) {
            *reg = value;
        }
    }

    fn active_rtc_register(&self) -> usize {
        self.mbc.active_rtc_reg as usize
    }

    fn video_mode(&self) -> i32 {
        self.video.mode
    }

    fn vram_current_bank(&self) -> i32 {
        self.video.vram_current_bank
    }

    fn read_vram_bank(&self, offset: usize) -> u8 {
        let index = (self.video.vram_current_bank as usize) * GB_SIZE_VRAM_BANK0 + offset;
        self.vram.get(index).copied().unwrap_or(0)
    }

    fn write_vram_bank(&mut self, offset: usize, value: u8) {
        let index = (self.video.vram_current_bank as usize) * GB_SIZE_VRAM_BANK0 + offset;
        if index < self.vram.len() {
            self.vram[index] = value;
            self.video.renderer_mut().sync_vram(index, value);
        }
    }

    fn read_vram(&self, offset: usize) -> u8 {
        self.vram.get(offset).copied().unwrap_or(0)
    }

    fn write_vram(&mut self, offset: usize, value: u8) {
        if offset < self.vram.len() {
            self.vram[offset] = value;
            self.video.renderer_mut().sync_vram(offset, value);
        }
    }

    fn notify_vram_write(&mut self, address: u16) {
        self.video.renderer_mut().write_vram(address);
    }

    fn read_oam(&self, offset: usize) -> u8 {
        self.oam.get(offset).copied().unwrap_or(0xFF)
    }

    fn write_oam(&mut self, offset: usize, value: u8) {
        if offset < self.oam.len() {
            self.oam[offset] = value;
            self.video.renderer_mut().sync_oam(offset, value);
        }
    }

    fn notify_oam_write(&mut self, offset: u16) {
        self.video.renderer_mut().write_oam(offset);
    }

    fn read_io(&mut self, io: &mut [u8; GB_SIZE_IO], register: u8) -> u8 {
        self.io = *io;
        let value = Io::read(self, register);
        *io = self.io;
        value
    }

    fn write_io(&mut self, io: &mut [u8; GB_SIZE_IO], register: u8, value: u8) {
        self.io = *io;
        Io::write(self, register, value);
        *io = self.io;
    }

    fn update_irqs(&mut self) {
        GbSystem::update_irqs(self);
    }

    fn set_ie(&mut self, value: u8) {
        self.ie = value;
    }

    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.cpu_blocked = blocked;
    }

    fn access_source(&self) -> MemoryAccessSource {
        self.access_source
    }

    fn set_access_source(&mut self, source: MemoryAccessSource) {
        self.access_source = source;
    }

    fn cycle_delta(&self) -> i32 {
        self.cpu.cycles
    }
}

/* ---- MbcHost ---- */

impl MbcHost for GbSystem {
    fn rom(&self) -> &[u8] {
        let len = self.rom_size.min(self.rom.len());
        &self.rom[..len]
    }

    fn sram(&self) -> &[u8] {
        &self.sram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.sram
    }

    fn sram_size(&self) -> usize {
        self.sram.len()
    }

    fn resize_sram(&mut self, size: usize) {
        GbSystem::resize_sram(self, size);
    }

    fn force_sram_size(&mut self, size: usize) {
        self.sram_size = size;
        GbSystem::resize_sram(self, size);
    }

    fn rtc_unix_time(&mut self) -> Option<i64> {
        None
    }

    fn has_rumble(&self) -> bool {
        self.rumble.is_some()
    }

    fn set_rumble(&mut self, enable: bool, since_last: u32) {
        if let Some(rumble) = &mut self.rumble {
            rumble.set_rumble(enable, since_last);
        }
        self.last_rumble = GbSystem::current_time(self);
    }

    fn current_time(&self) -> i32 {
        GbSystem::current_time(self)
    }

    fn cpu_pc(&self) -> u16 {
        self.cpu.regs.pc
    }

    fn set_active_region(&mut self) {
        self.active_region_dirty = true;
    }

    fn has_camera(&self) -> bool {
        self.camera_image.is_some()
    }

    fn request_camera_image(&mut self) -> Option<CameraImage<'_>> {
        self.camera_image.as_ref().map(|frame| CameraImage {
            data: &frame.data,
            stride: frame.stride,
            format: frame.format,
        })
    }

    fn alarm(&mut self) {
        self.alarm_count = self.alarm_count.wrapping_add(1);
    }

    fn gbx_metadata(&self) -> gb_mbc::GbxMetadata {
        gb_mbc::GbxMetadata {
            mbc: MbcMapper::from_raw(self.gbx.mbc).unwrap_or(MbcMapper::AutoDetect),
            rom_size: self.gbx.rom_size,
            ram_size: self.gbx.ram_size,
            mapper_vars: self.gbx.mapper_vars,
        }
    }
}

/* ---- TimerHost ---- */

impl TimerHost for GbSystem {
    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn execution_state(&self) -> i32 {
        i32::from(self.cpu.execution_state.0)
    }

    fn cycle_delta(&self) -> i32 {
        self.cpu.cycles
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io.get(usize::from(register)).copied().unwrap_or(0xFF)
    }

    fn write_io(&mut self, register: u8, value: u8) {
        if let Some(slot) = self.io.get_mut(usize::from(register)) {
            *slot = value;
        }
    }

    fn update_irqs(&mut self) {
        GbSystem::update_irqs(self);
    }

    fn audio_update_frame(&mut self) {
        let mut audio = core::mem::replace(&mut self.audio, Audio::new(2048, AudioStyle::Dmg));
        audio.update_frame(self);
        self.audio = audio;
    }
}

/* ---- SioHost ---- */

impl SioHost for GbSystem {
    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn cycle_delta(&self) -> i32 {
        self.cpu.cycles
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io.get(usize::from(register)).copied().unwrap_or(0xFF)
    }

    fn write_io(&mut self, register: u8, value: u8) {
        if let Some(slot) = self.io.get_mut(usize::from(register)) {
            *slot = value;
        }
    }

    fn update_irqs(&mut self) {
        GbSystem::update_irqs(self);
    }
}

/* ---- VideoHost ---- */

impl VideoHost for GbSystem {
    fn model(&self) -> VideoModel {
        model_video(self.model)
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io.get(usize::from(register)).copied().unwrap_or(0xFF)
    }

    fn write_io(&mut self, register: u8, value: u8) {
        if let Some(slot) = self.io.get_mut(usize::from(register)) {
            *slot = value;
        }
    }

    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.vram
    }

    fn oam(&self) -> &[u8] {
        &self.oam
    }

    fn oam_mut(&mut self) -> &mut [u8] {
        &mut self.oam
    }

    fn cycle_delta(&self) -> i32 {
        self.cpu.cycles
    }

    fn execution_state(&self) -> i32 {
        i32::from(self.cpu.execution_state.0)
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn update_irqs(&mut self) {
        GbSystem::update_irqs(self);
    }

    fn frame_started(&mut self) {
        GbSystem::frame_started(self);
    }

    fn frame_ended(&mut self) {
        GbSystem::frame_ended(self);
    }

    fn interrupt(&mut self) {
        GbSystem::interrupt(self);
    }

    fn post_frame(&mut self) {
        self.post_frame_count = self.post_frame_count.wrapping_add(1);
        if let Some(sync) = &mut self.sync {
            sync.post_frame();
        }
    }

    fn is_hdma(&self) -> bool {
        self.hdma_active
    }

    fn hdma_mode3(&mut self) {
        if self.memory_present() {
            let mut memory = self.take_memory();
            memory.hdma_remaining = 0x10;
            self.cpu_blocked = true;
            memory.deschedule_hdma();
            memory.schedule_hdma(self, 0);
            self.restore_memory(memory);
        } else {
            self.request_hdma_mode3();
        }
    }

    fn sgb_current_controller(&self) -> u8 {
        self.sgb_current_controller
    }

    fn set_sgb_current_controller(&mut self, value: u8) {
        self.sgb_current_controller = value;
    }

    fn sgb_controllers(&self) -> u8 {
        self.sgb_controllers
    }

    fn set_sgb_controllers(&mut self, value: u8) {
        self.sgb_controllers = value;
    }
}

/* ---- AudioHost ---- */

impl AudioHost for GbSystem {
    fn current_time(&self) -> i32 {
        GbSystem::current_time(self)
    }

    fn schedule_sample(&mut self, cycles: i32) {
        self.audio_sample_when = Some(GbSystem::current_time(self).wrapping_add(cycles));
    }

    fn deschedule_sample(&mut self) {
        self.audio_sample_when = None;
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io.get(usize::from(register)).copied().unwrap_or(0xFF)
    }

    fn write_io(&mut self, register: u8, value: u8) {
        if let Some(slot) = self.io.get_mut(usize::from(register)) {
            *slot = value;
        }
    }

    fn model(&self) -> u32 {
        u32::from(self.model.0)
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn timer_internal_div(&self) -> u32 {
        self.timer.internal_div
    }

    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.audio_buffer.extend_from_slice(samples);
    }

    fn clear_audio_buffer(&mut self) {
        self.audio_buffer.clear();
    }

    fn audio_buffer_available(&self) -> usize {
        self.audio_buffer.len()
    }

    fn lock_audio(&mut self) {
        if let Some(sync) = &mut self.sync {
            sync.lock_audio();
        }
    }

    fn consume_audio(&mut self) {
        if let Some(sync) = &mut self.sync {
            sync.consume_audio();
        }
    }

    fn has_stream(&self) -> bool {
        self.stream.is_some()
    }

    fn posts_audio_frame(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|stream| stream.posts_audio_frame())
    }

    fn posts_audio_buffer(&self) -> bool {
        self.stream
            .as_ref()
            .is_some_and(|stream| stream.posts_audio_buffer())
    }

    fn post_audio_frame(&mut self, left: i16, right: i16) {
        if let Some(stream) = &mut self.stream {
            stream.post_audio_frame(left, right);
        }
    }

    fn post_audio_buffer(&mut self, available: usize) {
        if let Some(stream) = &mut self.stream {
            stream.post_audio_buffer(available);
        }
    }

    fn produce_audio(&mut self) -> bool {
        let available = self.audio_buffer.len();
        let Some(sync) = &mut self.sync else {
            return true;
        };
        sync.produce_audio(available)
    }

    fn interrupt(&mut self) {
        GbSystem::interrupt(self);
    }
}

/* ---- IoHost ---- */

impl IoHost for GbSystem {
    fn read_io(&self, register: u8) -> u8 {
        self.io.get(usize::from(register)).copied().unwrap_or(0xFF)
    }

    fn write_io(&mut self, register: u8, value: u8) {
        if let Some(slot) = self.io.get_mut(usize::from(register)) {
            *slot = value;
        }
    }

    fn read_ie(&self) -> u8 {
        self.ie
    }

    fn write_ie(&mut self, value: u8) {
        self.ie = value;
    }

    fn model(&self) -> u32 {
        u32::from(self.model.0)
    }

    fn set_model(&mut self, model: u32) {
        self.model = gb_memory::GbModel(model as u8);
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn update_irqs(&mut self) {
        GbSystem::update_irqs(self);
    }

    fn sio_write_sb(&mut self, value: u8) {
        GbSystem::sio_write_sb(self, value);
    }

    fn sio_write_sc(&mut self, value: u8) {
        GbSystem::sio_write_sc(self, value);
    }

    fn timer_div_reset(&mut self) {
        let mut timer = core::mem::replace(&mut self.timer, Timer::new());
        timer.div_reset(self);
        self.timer = timer;
    }

    fn timer_update_tac(&mut self, value: u8) -> u8 {
        let mut timer = core::mem::replace(&mut self.timer, Timer::new());
        let result = timer.write_tac(self, value);
        self.timer = timer;
        result
    }

    fn timer_until_irq(&self) -> i32 {
        self.timer.until_irq(self)
    }

    fn timer_deschedule_irq(&mut self) {
        self.timer.deschedule_irq();
    }

    fn audio_enabled(&self) -> bool {
        self.audio.enable
    }

    fn audio_style(&self) -> u32 {
        match self.audio.style {
            AudioStyle::Dmg => GB_AUDIO_DMG,
            AudioStyle::Cgb => GB_AUDIO_CGB,
            AudioStyle::Agb => GB_AUDIO_AGB,
            AudioStyle::Gba => 3,
        }
    }

    fn audio_current_time(&self) -> i32 {
        GbSystem::current_time(self)
    }

    fn audio_run(&mut self, timestamp: i32, channels: u32) {
        let mut audio = core::mem::replace(&mut self.audio, Audio::new(2048, AudioStyle::Dmg));
        audio.run(self, timestamp, channels);
        self.audio = audio;
    }

    fn audio_write_nr10(&mut self, value: u8) {
        self.audio_write(value, 0x10);
    }
    fn audio_write_nr11(&mut self, value: u8) {
        self.audio_write(value, 0x11);
    }
    fn audio_write_nr12(&mut self, value: u8) {
        self.audio_write(value, 0x12);
    }
    fn audio_write_nr13(&mut self, value: u8) {
        self.audio_write(value, 0x13);
    }
    fn audio_write_nr14(&mut self, value: u8) {
        self.audio_write(value, 0x14);
    }
    fn audio_write_nr21(&mut self, value: u8) {
        self.audio_write(value, 0x16);
    }
    fn audio_write_nr22(&mut self, value: u8) {
        self.audio_write(value, 0x17);
    }
    fn audio_write_nr23(&mut self, value: u8) {
        self.audio_write(value, 0x18);
    }
    fn audio_write_nr24(&mut self, value: u8) {
        self.audio_write(value, 0x19);
    }
    fn audio_write_nr30(&mut self, value: u8) {
        self.audio_write(value, 0x1A);
    }
    fn audio_write_nr31(&mut self, value: u8) {
        self.audio_write(value, 0x1B);
    }
    fn audio_write_nr32(&mut self, value: u8) {
        self.audio_write(value, 0x1C);
    }
    fn audio_write_nr33(&mut self, value: u8) {
        self.audio_write(value, 0x1D);
    }
    fn audio_write_nr34(&mut self, value: u8) {
        self.audio_write(value, 0x1E);
    }
    fn audio_write_nr41(&mut self, value: u8) {
        self.audio_write(value, 0x20);
    }
    fn audio_write_nr42(&mut self, value: u8) {
        self.audio_write(value, 0x21);
    }
    fn audio_write_nr43(&mut self, value: u8) {
        self.audio_write(value, 0x22);
    }
    fn audio_write_nr44(&mut self, value: u8) {
        self.audio_write(value, 0x23);
    }
    fn audio_write_nr50(&mut self, value: u8) {
        self.audio_write(value, 0x24);
    }
    fn audio_write_nr51(&mut self, value: u8) {
        self.audio_write(value, 0x25);
    }
    fn audio_write_nr52(&mut self, value: u8) {
        self.audio_write(value, 0x26);
    }

    fn audio_playing_ch3(&self) -> bool {
        self.audio.playing_ch3
    }
    fn audio_ch3_readable(&self) -> bool {
        self.audio.ch3.readable
    }
    fn audio_ch3_window(&self) -> i32 {
        self.audio.ch3.window
    }
    fn audio_ch3_wave_byte(&self, index: usize) -> u8 {
        self.audio.ch3.wave_byte(index)
    }
    fn audio_ch3_set_wave_byte(&mut self, index: usize, value: u8) {
        self.audio.ch3.set_wave_byte(index, value);
    }
    fn audio_ch1_sample(&self) -> i8 {
        self.audio.ch1.sample
    }
    fn audio_ch2_sample(&self) -> i8 {
        self.audio.ch2.sample
    }
    fn audio_ch3_sample(&self) -> i8 {
        self.audio.ch3.sample
    }
    fn audio_ch4_sample(&self) -> i8 {
        self.audio.ch4.sample
    }

    fn video_process_dots(&mut self, cycles_late: u32) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.process_dots(self, cycles_late);
        self.video = video;
        self.flush_sgb_drain();
    }

    fn video_write_register(&mut self, address: u8, value: u8) -> u8 {
        self.video
            .renderer_mut()
            .write_video_register(u16::from(address), value)
    }

    fn video_write_lcdc(&mut self, value: u8) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.write_lcdc(self, value);
        self.video = video;
    }

    fn video_write_lyc(&mut self, value: u8) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.write_lyc(self, value);
        self.video = video;
    }

    fn video_write_palette(&mut self, address: u8, value: u8) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.write_palette(self, address, value);
        self.video = video;
    }

    fn video_write_stat(&mut self, value: u8) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.write_stat(self, value);
        self.video = video;
    }

    fn video_stat(&self) -> u8 {
        self.video.stat
    }

    fn video_write_sgb_packet(&mut self, data: &[u8; 16]) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.write_sgb_packet(self, data);
        if video.take_sgb_transfer_pending() {
            self.sgb_transfer_pending = true;
        }
        self.video = video;
    }

    fn video_disable_cgb(&mut self) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.disable_cgb(self);
        self.video = video;
    }

    fn video_switch_bank(&mut self, value: u8) {
        let mut video = {
            let replacement = self.fresh_video();
            core::mem::replace(&mut self.video, replacement)
        };
        video.switch_bank(self, value);
        self.video = video;
    }

    fn video_bcp_index(&self) -> i32 {
        self.video.bcp_index
    }
    fn video_set_bcp_index(&mut self, index: i32) {
        self.video.bcp_index = index;
    }
    fn video_bcp_increment(&self) -> bool {
        self.video.bcp_increment
    }
    fn video_set_bcp_increment(&mut self, increment: bool) {
        self.video.bcp_increment = increment;
    }
    fn video_ocp_index(&self) -> i32 {
        self.video.ocp_index
    }
    fn video_set_ocp_index(&mut self, index: i32) {
        self.video.ocp_index = index;
    }
    fn video_ocp_increment(&self) -> bool {
        self.video.ocp_increment
    }
    fn video_set_ocp_increment(&mut self, increment: bool) {
        self.video.ocp_increment = increment;
    }
    fn video_palette_word(&self, index: usize) -> u16 {
        self.video.palette.get(index).copied().unwrap_or(0)
    }
    fn video_set_stat(&mut self, value: u8) {
        self.video.stat = value;
    }

    fn memory_dma(&mut self, base: u16) {
        if self.memory_present() {
            let mut memory = self.take_memory();
            memory.dma(self, base);
            self.restore_memory(memory);
        }
    }

    fn memory_write_hdma5(&mut self, value: u8) -> u8 {
        if self.memory_present() {
            let mut memory = self.take_memory();
            let result = memory.write_hdma5(self, value);
            self.restore_memory(memory);
            result
        } else {
            value
        }
    }

    fn memory_switch_wram_bank(&mut self, bank: i32) {
        if self.memory_present() {
            let mut memory = self.take_memory();
            memory.switch_wram_bank(bank);
            self.restore_memory(memory);
        }
    }

    fn unmap_bios(&mut self) {
        GbSystem::unmap_bios(self);
    }

    fn key_source(&self) -> u8 {
        self.key_source
    }

    fn allow_opposing_directions(&self) -> bool {
        self.allow_opposing_directions
    }

    fn invoke_keys_read(&mut self) {
        if self
            .core_callbacks
            .iter()
            .any(|callbacks| callbacks.keys_read)
        {
            self.keys_read_count = self.keys_read_count.wrapping_add(1);
        }
    }

    fn sgb_current_controller(&self) -> u8 {
        self.sgb_current_controller
    }
    fn set_sgb_current_controller(&mut self, value: u8) {
        self.sgb_current_controller = value;
    }
    fn sgb_controllers(&self) -> u8 {
        self.sgb_controllers
    }
    fn set_sgb_controllers(&mut self, value: u8) {
        self.sgb_controllers = value;
    }
    fn sgb_bit(&self) -> i32 {
        self.sgb_bit
    }
    fn set_sgb_bit(&mut self, bit: i32) {
        self.sgb_bit = bit;
    }
    fn sgb_current_bits(&self) -> u8 {
        self.current_sgb_bits
    }
    fn set_sgb_current_bits(&mut self, bits: u8) {
        self.current_sgb_bits = bits;
    }
    fn sgb_increment(&self) -> bool {
        self.sgb_increment
    }
    fn set_sgb_increment(&mut self, increment: bool) {
        self.sgb_increment = increment;
    }
    fn sgb_packet_byte(&self, index: usize) -> u8 {
        self.sgb_packet.get(index).copied().unwrap_or(0)
    }
    fn set_sgb_packet_byte(&mut self, index: usize, value: u8) {
        if let Some(slot) = self.sgb_packet.get_mut(index) {
            *slot = value;
        }
    }
    fn clear_sgb_packet(&mut self) {
        self.sgb_packet = [0; 16];
    }

    fn audio_set_enable(&mut self, enable: bool) {
        self.audio.enable = enable;
    }
    fn audio_set_playing_ch(&mut self, channel: usize, playing: bool) {
        match channel {
            0 => self.audio.playing_ch1 = playing,
            1 => self.audio.playing_ch2 = playing,
            2 => self.audio.playing_ch3 = playing,
            3 => self.audio.playing_ch4 = playing,
            _ => {}
        }
    }
    fn audio_square_frequency(&self, channel: usize) -> i32 {
        match channel {
            0 => self.audio.ch1.control.frequency,
            1 => self.audio.ch2.control.frequency,
            _ => 0,
        }
    }
    fn audio_set_square_frequency(&mut self, channel: usize, value: i32) {
        match channel {
            0 => self.audio.ch1.control.frequency = value,
            1 => self.audio.ch2.control.frequency = value,
            _ => {}
        }
    }
    fn audio_square_stop(&self, channel: usize) -> bool {
        match channel {
            0 => self.audio.ch1.control.stop,
            1 => self.audio.ch2.control.stop,
            _ => false,
        }
    }
    fn audio_set_square_stop(&mut self, channel: usize, stop: bool) {
        match channel {
            0 => self.audio.ch1.control.stop = stop,
            1 => self.audio.ch2.control.stop = stop,
            _ => {}
        }
    }
    fn audio_wave_rate(&self) -> i32 {
        self.audio.ch3.rate
    }
    fn audio_set_wave_rate(&mut self, rate: i32) {
        self.audio.ch3.rate = rate;
    }
    fn audio_wave_stop(&self) -> bool {
        self.audio.ch3.stop
    }
    fn audio_set_wave_stop(&mut self, stop: bool) {
        self.audio.ch3.stop = stop;
    }
    fn audio_noise_stop(&self) -> bool {
        self.audio.ch4.stop
    }
    fn audio_set_noise_stop(&mut self, stop: bool) {
        self.audio.ch4.stop = stop;
    }
}

impl GbSystem {
    fn audio_write(&mut self, value: u8, register: u8) {
        let mut audio = core::mem::replace(&mut self.audio, Audio::new(2048, AudioStyle::Dmg));
        audio.write_register(self, register, value);
        self.audio = audio;
    }
}

/* ---- gb_overrides::Gb ---- */

impl gb_overrides::Gb for GbSystem {
    fn model(&self) -> gb_overrides::Model {
        gb_overrides::Model::from_raw(i32::from(self.model.0))
            .unwrap_or(gb_overrides::Model::AutoDetect)
    }

    fn set_model(&mut self, model: gb_overrides::Model) {
        self.model = gb_memory::GbModel(model as u8);
    }

    fn reinitialize_renderer(&mut self) {
        let model = model_video(self.model);
        let borders = self.video.sgb_borders;
        let sgb = &self.video.sgb;
        if let Some(renderer) = self.renderer.borrow_mut().as_mut() {
            renderer.deinit();
            renderer.init(model, borders);
            renderer.sync_sgb_memory(sgb);
        }
    }

    fn mbc_type(&self) -> i32 {
        self.mbc.mbc_type as i32
    }

    fn set_mbc_type(&mut self, mbc: i32) {
        self.mbc.mbc_type = MbcMapper::from_raw(mbc).unwrap_or(MbcMapper::AutoDetect);
    }

    fn reinitialize_mbc(&mut self) {
        let mut mbc = self.mbc;
        mbc.init(self);
        self.mbc = mbc;
    }

    fn set_palette(&mut self, index: u32, color: u32) {
        self.video.set_palette(index as usize, color);
    }

    fn rom(&self) -> Option<&[u8]> {
        if self.rom.is_empty() {
            None
        } else {
            Some(&self.rom[..self.rom_size.min(self.rom.len())])
        }
    }
}

impl GbSystem {
    /// `GBOverrideApplyDefaults`.
    pub fn apply_default_overrides(&mut self) {
        gb_overrides::apply_defaults(self);
    }

    /// `GBOverrideApply`.
    pub fn apply_override(&mut self, override_: &gb_overrides::Override) {
        gb_overrides::apply(self, override_);
    }
}
