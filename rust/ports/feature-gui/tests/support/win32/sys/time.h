#ifndef ORACLE_SYS_TIME_H
#define ORACLE_SYS_TIME_H

// `gui-runner.c` includes <sys/time.h>; the GUI ports upstream are POSIX or console
// platforms. The oracle never calls gettimeofday, but the translation unit has to build.
#include <winsock2.h>

#include <stdint.h>

static __inline int gettimeofday(struct timeval* tv, void* timezone) {
	(void) timezone;
	FILETIME filetime;
	ULARGE_INTEGER ticks;
	GetSystemTimeAsFileTime(&filetime);
	ticks.LowPart = filetime.dwLowDateTime;
	ticks.HighPart = filetime.dwHighDateTime;
	uint64_t micros = ticks.QuadPart / 10 - 11644473600000000ULL;
	tv->tv_sec = (long) (micros / 1000000);
	tv->tv_usec = (long) (micros % 1000000);
	return 0;
}

#endif
