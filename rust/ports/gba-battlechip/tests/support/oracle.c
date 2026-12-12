/* Differential-test oracle for the GBA BattleChip Gate port.
 *
 * `src/gba/extra/battlechip.c` is compiled unmodified. This file supplies the fake machine it
 * reaches into through `driver->p->p->memory.io` and the logging symbols the translation unit
 * references. Every accessor exposes the C device state a differential test compares against
 * the Rust port.
 */

#include <mgba/core/log.h>
#include <mgba/gba/interface.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/io.h>
#include <mgba/internal/gba/sio.h>

#include <stdarg.h>
#include <stdint.h>
#include <stdlib.h>

/* ------------------------------------------------------------------------- */
/* Logging: the ported paths have no observable log side effect.              */

int mLogGenerateCategory(const char* name, const char* id) {
	(void) name;
	(void) id;
	return 0;
}

void mLog(int category, enum mLogLevel level, const char* format, ...) {
	(void) category;
	(void) level;
	(void) format;
}

/* ------------------------------------------------------------------------- */
/* The fake machine and the driver under test.                                */

struct Oracle {
	struct GBA gba;
	struct GBASIOBattlechipGate gate;
};

void* oracle_new(void) {
	struct Oracle* oracle = calloc(1, sizeof(*oracle));
	oracle->gba.sio.p = &oracle->gba;
	GBASIOBattlechipGateCreate(&oracle->gate);
	oracle->gate.d.p = &oracle->gba.sio;
	return oracle;
}

void oracle_free(void* pointer) {
	free(pointer);
}

void oracle_init(void* pointer) {
	struct Oracle* oracle = pointer;
	oracle->gate.d.init(&oracle->gate.d);
}

uint16_t oracle_write_siocnt(void* pointer, uint16_t value) {
	struct Oracle* oracle = pointer;
	return oracle->gate.d.writeSIOCNT(&oracle->gate.d, value);
}

int32_t oracle_handles_mode(void* pointer, int32_t mode) {
	struct Oracle* oracle = pointer;
	return oracle->gate.d.handlesMode(&oracle->gate.d, (enum GBASIOMode) mode);
}

int32_t oracle_connected_devices(void* pointer) {
	struct Oracle* oracle = pointer;
	return oracle->gate.d.connectedDevices(&oracle->gate.d);
}

/* `memory.io[GBA_REG(SIOMLT_SEND)]`, the word `finishMultiplayer` reads. */
void oracle_write_siomlt_send(void* pointer, uint16_t value) {
	struct Oracle* oracle = pointer;
	oracle->gba.memory.io[GBA_REG(SIOMLT_SEND)] = value;
}

void oracle_finish_multiplayer(void* pointer, uint16_t out[4]) {
	struct Oracle* oracle = pointer;
	oracle->gate.d.finishMultiplayer(&oracle->gate.d, out);
}

uint16_t oracle_chip_id(void* pointer) {
	return ((struct Oracle*) pointer)->gate.chipId;
}

void oracle_set_chip_id(void* pointer, uint16_t chipId) {
	((struct Oracle*) pointer)->gate.chipId = chipId;
}

int32_t oracle_flavor(void* pointer) {
	return ((struct Oracle*) pointer)->gate.flavor;
}

void oracle_set_flavor(void* pointer, int32_t flavor) {
	((struct Oracle*) pointer)->gate.flavor = flavor;
}

int32_t oracle_state(void* pointer) {
	return ((struct Oracle*) pointer)->gate.state;
}

void oracle_set_state(void* pointer, int32_t state) {
	((struct Oracle*) pointer)->gate.state = state;
}

uint16_t oracle_data(void* pointer, int32_t index) {
	return ((struct Oracle*) pointer)->gate.data[index];
}

void oracle_set_data(void* pointer, int32_t index, uint16_t value) {
	((struct Oracle*) pointer)->gate.data[index] = value;
}
