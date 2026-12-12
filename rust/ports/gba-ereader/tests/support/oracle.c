/* Differential-test oracle for the GBA e-Reader port.
 *
 * `src/gba/cart/ereader.c` is compiled unmodified. This file supplies the machine it reaches
 * into: a heap `struct GBA` with a save medium, the mapped-memory wrappers the dot buffer uses,
 * and the IRQ sink. Every wrapper exposes the C state a differential test compares against the
 * Rust port.
 */

#include <mgba/core/log.h>
#include <mgba/gba/interface.h>
#include <mgba/internal/gba/cart/ereader.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/memory.h>
#include <mgba/internal/gba/savedata.h>
#include <mgba-util/common.h>
#include <mgba-util/memory.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* ------------------------------------------------------------------------- */
/* Logging: none of the ported paths has an observable log side effect.       */

int _mLOG_CAT_GBA_HW;

int mLogGenerateCategory(const char* name, const char* id) {
	UNUSED(name);
	UNUSED(id);
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	UNUSED(category);
	UNUSED(level);
	UNUSED(format);
}

/* ------------------------------------------------------------------------- */
/* The allocator wrappers `GBACartEReaderScan` uses for the dot buffer.       */

void* anonymousMemoryMap(size_t size) {
	return calloc(1, size ? size : 1);
}

void mappedMemoryFree(void* memory, size_t size) {
	UNUSED(size);
	free(memory);
}

/* ------------------------------------------------------------------------- */
/* The IRQ sink. The tests hold a lock while an oracle is alive.              */

static int g_irqCount;
static uint8_t g_irqLast;
static uint32_t g_irqLate;

void GBARaiseIRQ(struct GBA* gba, enum GBAIRQ irq, uint32_t cyclesLate) {
	UNUSED(gba);
	++g_irqCount;
	g_irqLast = (uint8_t) irq;
	g_irqLate = cyclesLate;
}

/* ------------------------------------------------------------------------- */
/* The fake machine.                                                          */

struct OracleGba {
	struct GBA* gba;
	uint8_t* save;
	size_t saveSize;
};

void* oracle_new(void) {
	struct OracleGba* oracle = calloc(1, sizeof(*oracle));
	struct GBA* gba = calloc(1, sizeof(*gba));
	oracle->gba = gba;
	oracle->saveSize = 0x20000;
	oracle->save = calloc(1, oracle->saveSize);
	gba->memory.savedata.data = oracle->save;
	gba->memory.savedata.type = GBA_SAVEDATA_SRAM;
	gba->memory.ereader.p = gba;
	g_irqCount = 0;
	g_irqLast = 0;
	g_irqLate = 0;
	return oracle;
}

void oracle_free(void* pointer) {
	struct OracleGba* oracle = pointer;
	if (!oracle) {
		return;
	}
	GBACartEReaderDeinit(&oracle->gba->memory.ereader);
	free(oracle->save);
	free(oracle->gba);
	free(oracle);
}

struct GBA* oracle_gba(void* pointer) {
	return ((struct OracleGba*) pointer)->gba;
}

void oracle_init_ereader(void* pointer) {
	GBACartEReaderInit(&((struct OracleGba*) pointer)->gba->memory.ereader);
}

void oracle_deinit_ereader(void* pointer) {
	GBACartEReaderDeinit(&((struct OracleGba*) pointer)->gba->memory.ereader);
}

void oracle_write(void* pointer, uint32_t address, uint16_t value) {
	GBACartEReaderWrite(&((struct OracleGba*) pointer)->gba->memory.ereader, address, value);
}

void oracle_write_flash(void* pointer, uint32_t address, uint8_t value) {
	GBACartEReaderWriteFlash(&((struct OracleGba*) pointer)->gba->memory.ereader, address, value);
}

uint16_t oracle_read(void* pointer, uint32_t address) {
	return GBACartEReaderRead(&((struct OracleGba*) pointer)->gba->memory.ereader, address);
}

uint8_t oracle_read_flash(void* pointer, uint32_t address) {
	return GBACartEReaderReadFlash(&((struct OracleGba*) pointer)->gba->memory.ereader, address);
}

void oracle_scan(void* pointer, const void* data, size_t size) {
	GBACartEReaderScan(&((struct OracleGba*) pointer)->gba->memory.ereader, data, size);
}

int oracle_queue_card(void* pointer, const void* data, size_t size) {
	struct GBACartEReader* ereader = &((struct OracleGba*) pointer)->gba->memory.ereader;
	int i;
	for (i = 0; i < EREADER_CARDS_MAX; ++i) {
		if (ereader->cards[i].data) {
			continue;
		}
		ereader->cards[i].data = malloc(size ? size : 1);
		memcpy(ereader->cards[i].data, data, size);
		ereader->cards[i].size = size;
		return 1;
	}
	return 0;
}

uint32_t oracle_devices(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.hw.devices;
}

uint8_t oracle_savedata(void* pointer, uint32_t offset) {
	struct OracleGba* oracle = pointer;
	if (offset >= oracle->saveSize) {
		return 0;
	}
	return oracle->save[offset];
}

void oracle_savedata_write(void* pointer, uint32_t offset, uint8_t value) {
	struct OracleGba* oracle = pointer;
	if (offset < oracle->saveSize) {
		oracle->save[offset] = value;
	}
}

int oracle_irq_count(void) {
	return g_irqCount;
}

uint8_t oracle_irq_last(void) {
	return g_irqLast;
}

uint32_t oracle_irq_late(void) {
	return g_irqLate;
}

void oracle_irq_reset(void) {
	g_irqCount = 0;
	g_irqLast = 0;
	g_irqLate = 0;
}

/* ------------------------------------------------------------------------- */
/* State snapshots: the same fixed layout the Rust crate's save_state uses.   */

size_t oracle_state_size(void) {
	return 200;
}

void oracle_save_state(void* pointer, uint8_t* out) {
	struct GBACartEReader* ereader = &((struct OracleGba*) pointer)->gba->memory.ereader;
	uint16_t word;
	int i;
	out[0] = ereader->registerControl0;
	out[1] = ereader->registerControl1;
	word = ereader->registerLed;
	memcpy(&out[2], &word, 2);
	word = ereader->registerUnk;
	memcpy(&out[4], &word, 2);
	word = ereader->registerReset;
	memcpy(&out[6], &word, 2);
	for (i = 0; i < 44; ++i) {
		word = ereader->data[i];
		memcpy(&out[8 + i * 2], &word, 2);
	}
	memcpy(&out[96], ereader->serial, 92);
	out[188] = (uint8_t) ereader->state;
	out[189] = (uint8_t) ereader->command;
	out[190] = ereader->activeRegister;
	out[191] = ereader->byte;
	memcpy(&out[192], &ereader->scanX, 4);
	memcpy(&out[196], &ereader->scanY, 4);
}

void oracle_load_state(void* pointer, const uint8_t* in) {
	struct GBACartEReader* ereader = &((struct OracleGba*) pointer)->gba->memory.ereader;
	uint16_t word;
	int i;
	ereader->registerControl0 = in[0];
	ereader->registerControl1 = in[1];
	memcpy(&word, &in[2], 2);
	ereader->registerLed = word;
	memcpy(&word, &in[4], 2);
	ereader->registerUnk = word;
	memcpy(&word, &in[6], 2);
	ereader->registerReset = word;
	for (i = 0; i < 44; ++i) {
		memcpy(&word, &in[8 + i * 2], 2);
		ereader->data[i] = word;
	}
	memcpy(ereader->serial, &in[96], 92);
	ereader->state = in[188];
	ereader->command = in[189];
	ereader->activeRegister = in[190];
	ereader->byte = in[191];
	memcpy(&ereader->scanX, &in[192], 4);
	memcpy(&ereader->scanY, &in[196], 4);
}

/* ------------------------------------------------------------------------- */
/* Field getters.                                                             */

uint16_t oracle_data(void* pointer, int index) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.data[index];
}

uint8_t oracle_serial(void* pointer, int index) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.serial[index];
}

uint16_t oracle_register_unk(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.registerUnk;
}

uint16_t oracle_register_reset(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.registerReset;
}

uint8_t oracle_control0(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.registerControl0;
}

uint8_t oracle_control1(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.registerControl1;
}

uint16_t oracle_led(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.registerLed;
}

int oracle_state_machine(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.state;
}

int oracle_command(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.command;
}

int oracle_active_register(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.activeRegister;
}

int oracle_byte(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.byte;
}

int oracle_scan_x(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.scanX;
}

int oracle_scan_y(void* pointer) {
	return ((struct OracleGba*) pointer)->gba->memory.ereader.scanY;
}

const uint8_t* oracle_dots(void* pointer, size_t* size) {
	struct GBACartEReader* ereader = &((struct OracleGba*) pointer)->gba->memory.ereader;
	if (!ereader->dots) {
		*size = 0;
		return NULL;
	}
	*size = EREADER_DOTCODE_SIZE;
	return ereader->dots;
}
