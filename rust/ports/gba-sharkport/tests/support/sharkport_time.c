/* Compiles the unmodified src/gba/sharkport.c with a deterministic clock.
 *
 * The C original formats the export timestamp with time()/localtime(). The system headers are
 * included first (so their declarations are not renamed), then the two calls are redirected to
 * the stubs in oracle.c. This keeps the original source untouched and the exported bytes
 * reproducible without depending on the host timezone or locale-sensitive wall clock.
 */

#include <mgba/internal/arm/macros.h>
#include <mgba/internal/gba/gba.h>
#include <mgba/internal/gba/sharkport.h>
#include <mgba-util/vfs.h>

#include <time.h>

time_t oracle_fixed_time(time_t* out);
struct tm* oracle_fixed_localtime(const time_t* clock);

#define time oracle_fixed_time
#define localtime oracle_fixed_localtime

#include "../../../../../src/gba/sharkport.c"
