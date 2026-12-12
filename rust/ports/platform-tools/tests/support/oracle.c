/* Oracle for the platform tool ports.
 *
 * `src/platform/posix/memory.c` is compiled unmodified with `DISABLE_ANON_MMAP`, and its
 * symbols are renamed by build.rs so they do not collide with `src/util/memory.c` from the
 * `feature-cli` oracle. The wrappers below expose the allocation contract and the libc
 * conversions the Rust ports reimplement.
 */

#include <errno.h>
#include <limits.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Renamed by build.rs. */
void* platform_oracle_anonymous_memory_map(size_t size);
void platform_oracle_mapped_memory_free(void* memory, size_t size);

void* oracle_anon_alloc(size_t size) {
	return platform_oracle_anonymous_memory_map(size);
}

void oracle_anon_free(void* memory, size_t size) {
	platform_oracle_mapped_memory_free(memory, size);
}

int oracle_anon_is_zero(const void* memory, size_t size) {
	const unsigned char* bytes = memory;
	size_t i;
	for (i = 0; i < size; ++i) {
		if (bytes[i]) {
			return 0;
		}
	}
	return 1;
}

/* C `%g` with the default precision, for the perf report differential test. */
void oracle_format_g(double value, char* out, size_t size) {
	if (!size) {
		return;
	}
	snprintf(out, size, "%g", value);
}

/* `strtoul(text, NULL, 10)` and its errno, as the perf and fuzz option handlers use it. */
unsigned long oracle_strtoul10(const char* text, int* errorOut) {
	errno = 0;
	unsigned long value = strtoul(text, NULL, 10);
	*errorOut = errno;
	return value;
}

/* `strtol(text, &end, 0)` plus the end pointer test `_parseSwi` performs. */
int oracle_parse_swi(const char* text, int* out) {
	char* parseEnd;
	errno = 0;
	long swi = strtol(text, &parseEnd, 0);
	if (errno || swi > UINT8_MAX || *parseEnd) {
		return 0;
	}
	*out = (int) swi;
	return 1;
}
