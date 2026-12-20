/* Freestanding unistd.h shim for the wasm32 libleptris build.
 *
 * The leptris crate's wasm shim ships assert/ctype/errno/math/pthread/
 * regex/stdio/stdlib/string/strings/sys/stat/time headers but no unistd.h,
 * while libleptris >= 1.9.470 includes <unistd.h> for getcwd() in
 * common/uri_base.c. The wasm build passes this directory through
 * CFLAGS_wasm32_unknown_unknown. getcwd() returns "." so relative URI
 * resolution degrades to the given path, matching the engine's own
 * "no working directory to ride" fallback.
 */
#ifndef ARROLIO_WASM_UNISTD_H
#define ARROLIO_WASM_UNISTD_H

#include <stddef.h>

static inline char *getcwd(char *buf, size_t size) {
  if (buf && size > 1) {
    buf[0] = '.';
    buf[1] = '\0';
    return buf;
  }
  return 0;
}

#endif /* ARROLIO_WASM_UNISTD_H */
