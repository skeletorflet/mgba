/* Shared layout for the GBA BIOS oracle and its Rust mirror.
 *
 * The Rust differential tests build this struct manually (see tests/support/host.rs), so the
 * layout must stay plain-old-data with fixed-width fields. sizeof is checked at runtime. */

#ifndef GBA_BIOS_ORACLE_H
#define GBA_BIOS_ORACLE_H

#include <stddef.h>
#include <stdint.h>

#define ORACLE_EWRAM_SIZE 0x40000
#define ORACLE_IWRAM_SIZE 0x08000
#define ORACLE_PALETTE_SIZE 0x00400
#define ORACLE_VRAM_SIZE 0x18000
#define ORACLE_OAM_SIZE 0x00400
#define ORACLE_WAVEDATA_SIZE 0x00020
#define ORACLE_BIOS_SIZE 0x04000
#define ORACLE_ROM_SIZE 0x40000

#define ORACLE_EWRAM_OFF 0x00000
#define ORACLE_IWRAM_OFF (ORACLE_EWRAM_OFF + ORACLE_EWRAM_SIZE)
#define ORACLE_PALETTE_OFF (ORACLE_IWRAM_OFF + ORACLE_IWRAM_SIZE)
#define ORACLE_VRAM_OFF (ORACLE_PALETTE_OFF + ORACLE_PALETTE_SIZE)
#define ORACLE_OAM_OFF (ORACLE_VRAM_OFF + ORACLE_VRAM_SIZE)
#define ORACLE_WAVEDATA_OFF (ORACLE_OAM_OFF + ORACLE_OAM_SIZE)
#define ORACLE_BIOS_OFF (ORACLE_WAVEDATA_OFF + ORACLE_WAVEDATA_SIZE)
#define ORACLE_ROM_OFF (ORACLE_BIOS_OFF + ORACLE_BIOS_SIZE)
#define ORACLE_IMAGE_SIZE (ORACLE_ROM_OFF + ORACLE_ROM_SIZE)

#define ORACLE_VIDEO_REGISTER_MAX 16
#define ORACLE_LOG_MAX 64

struct OracleBiosState {
	uint32_t gprs[16];
	uint32_t cpsr;
	uint32_t spsr;
	int32_t executionMode;
	int32_t privilegeMode;
	int32_t halted;
	int32_t cycles;
	int32_t nextEvent;
	int32_t bankedRegs[6][7];
	int32_t bankedSpsrs[6];
	uint32_t prefetch[2];
	uint32_t activeMask;
	int32_t memoryActiveRegion;
	int32_t accessSource;
	uint32_t activeSeqCycles32;
	uint32_t activeSeqCycles16;
	uint32_t activeNonseqCycles32;
	uint32_t activeNonseqCycles16;
	uint32_t biosStall;
	uint32_t biosPrefetch;
	int32_t fullBios;
	int32_t vbaBugCompat;
	uint16_t io[512];
	uint32_t raiseSwiCount;
	uint32_t stopCount;
	uint32_t printFlushCount;
	uint32_t readCpsrCount;
	uint32_t videoResetCount;
	uint32_t videoRegisterCount;
	uint32_t videoRegisterAddress[ORACLE_VIDEO_REGISTER_MAX];
	uint32_t videoRegisterValue[ORACLE_VIDEO_REGISTER_MAX];
	uint32_t logCount;
	uint32_t logLevels[ORACLE_LOG_MAX];
};

struct OracleBios;

struct OracleBios* oracle_bios_new(void);
void oracle_bios_free(struct OracleBios*);
size_t oracle_bios_state_size(void);
size_t oracle_bios_image_size(void);

void oracle_bios_set_state(struct OracleBios*, const struct OracleBiosState*);
void oracle_bios_get_state(struct OracleBios*, struct OracleBiosState*);

void oracle_bios_set_image(struct OracleBios*, const uint8_t* image);
void oracle_bios_get_image(struct OracleBios*, uint8_t* image);

void oracle_bios_swi16(struct OracleBios*, int immediate);
void oracle_bios_swi32(struct OracleBios*, int immediate);
uint32_t oracle_bios_checksum(struct OracleBios*, size_t size);

/* C conversions, used to validate the Rust helpers that mirror them. */
int32_t oracle_float_to_i32(float value);
int16_t oracle_float_to_i16(float value);
float oracle_exp2f(float value);
float oracle_sinf(float value);
float oracle_cosf(float value);

#endif
