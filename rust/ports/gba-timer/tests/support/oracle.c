/* Test oracle for the GBA timer port.
 *
 * src/gba/timer.c and src/core/timing.c are the real C implementations. This file provides the
 * allocation that normally lives in struct GBA, the io.c arms that call into the timer unit, and
 * the two external symbols timer.c needs (GBARaiseIRQ, GBAAudioSampleFIFO).
 *
 * The io.c helpers are reproduced here because linking io.c pulls in DMA, SIO, audio and memory
 * subsystems that have nothing to do with the timer unit. The arms below are byte-for-byte the
 * ones in io.c: TMnCNT_H is masked with 0x00C7, TMnCNT_L reads update the timer two cycles late.
 *
 * GBARaiseIRQ records the IRQ and its cycles-late value instead of scheduling GBATestIRQ, which
 * is the only observable effect the timer unit has on the machine for these tests.
 *
 * struct Oracle has struct GBA as its first member, so GBARaiseIRQ can recover it by a plain
 * pointer cast; this keeps concurrent tests independent without globals.
 */

#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/timer.h>

#include <stdint.h>
#include <stdlib.h>

#define ORACLE_IRQ_LOG_CAPACITY 16384

struct Oracle {
	struct GBA gba;
	int32_t relativeCycles;
	int32_t nextEvent;
	size_t irqCount;
	uint32_t irqLog[ORACLE_IRQ_LOG_CAPACITY];
	uint32_t irqLateLog[ORACLE_IRQ_LOG_CAPACITY];
};

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	struct Oracle* oracle = (struct Oracle*) gba;
	if (oracle->irqCount < ORACLE_IRQ_LOG_CAPACITY) {
		oracle->irqLog[oracle->irqCount] = (uint32_t) irq;
		oracle->irqLateLog[oracle->irqCount] = cyclesLate;
		++oracle->irqCount;
	}
}

void GBAAudioSampleFIFO(struct GBAAudio* audio, int fifoId, int32_t cycles) {
	(void) audio;
	(void) fifoId;
	(void) cycles;
}

void* oracle_timer_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	mTimingInit(&oracle->gba.timing, &oracle->relativeCycles, &oracle->nextEvent);
	oracle->gba.audio.enable = false;
	GBATimerInit(&oracle->gba);
	return oracle;
}

void oracle_timer_free(void* handle) {
	free(handle);
}

static unsigned _counterIndex(int timer) {
	return GBA_REG(TM0CNT_LO) + (unsigned) (timer << 1);
}

static unsigned _controlIndex(int timer) {
	return GBA_REG(TM0CNT_HI) + (unsigned) (timer << 1);
}

void oracle_write_lo(void* handle, int timer, uint16_t value) {
	struct Oracle* oracle = (struct Oracle*) handle;
	GBATimerWriteTMCNT_LO(&oracle->gba, timer, value);
}

void oracle_write_hi(void* handle, int timer, uint16_t value) {
	struct Oracle* oracle = (struct Oracle*) handle;
	value &= 0x00C7;
	GBATimerWriteTMCNT_HI(&oracle->gba, timer, value);
	oracle->gba.memory.io[_controlIndex(timer)] = value;
}

uint16_t oracle_read_lo(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	GBATimerUpdateRegister(&oracle->gba, timer, 2);
	return oracle->gba.memory.io[_counterIndex(timer)];
}

int32_t oracle_tick(void* handle, int32_t cycles) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingTick(&oracle->gba.timing, cycles);
}

int32_t oracle_next_event(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingNextEvent(&oracle->gba.timing);
}

void oracle_set_relative(void* handle, int32_t relative) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->relativeCycles = relative;
}

uint32_t oracle_master(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.timing.masterCycles;
}

int32_t oracle_current(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingCurrentTime(&oracle->gba.timing);
}

uint16_t oracle_counter(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.memory.io[_counterIndex(timer)];
}

uint16_t oracle_control(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.memory.io[_controlIndex(timer)];
}

uint16_t oracle_reload(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.timers[timer].reload;
}

int32_t oracle_last_event(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->gba.timers[timer].lastEvent;
}

uint32_t oracle_flags(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return (uint32_t) oracle->gba.timers[timer].flags;
}

int32_t oracle_is_scheduled(void* handle, int timer) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return mTimingIsScheduled(&oracle->gba.timing, &oracle->gba.timers[timer].event) ? 1 : 0;
}

size_t oracle_irq_count(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->irqCount;
}

uint32_t oracle_irq_at(void* handle, size_t index) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->irqLog[index];
}

uint32_t oracle_irq_late_at(void* handle, size_t index) {
	struct Oracle* oracle = (struct Oracle*) handle;
	return oracle->irqLateLog[index];
}

void oracle_clear_irqs(void* handle) {
	struct Oracle* oracle = (struct Oracle*) handle;
	oracle->irqCount = 0;
}
