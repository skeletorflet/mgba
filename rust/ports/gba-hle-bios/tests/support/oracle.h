#ifndef GBA_HLE_BIOS_ORACLE_H
#define GBA_HLE_BIOS_ORACLE_H

#include <stddef.h>
#include <stdint.h>

#define ORACLE_BIOS_SIZE 0x4000

/* Size of the linked `hleBios` array (GBA_SIZE_BIOS). */
size_t oracle_hle_bios_size(void);

/* Copies the linked `hleBios` array into `out`. */
void oracle_hle_bios_image(uint8_t* out);

#endif
