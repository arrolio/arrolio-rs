/*
 * Standalone syscall stubs for the Emscripten libc objects pulled in by the
 * vendored yeptris build on wasm32-unknown-unknown.
 *
 * The yeptris crate compiles its C engine with emcc and links Emscripten's
 * libc.a into the module. Objects such as fopen.o / __fdopen.o / tzset.o /
 * mktime.o reference the Emscripten JS-runtime imports below, which do not
 * exist in a wasm-bindgen module. These stubs follow emscripten's
 * system/lib/standalone/standalone.c contract: file syscalls fail with
 * -ENOSYS/-EPERM and the time hooks report no data (tm unchanged).
 * Deliberately include-free: no wasm32 libc headers exist at this point
 * beyond the shim directories; wasm time_t is 64-bit.
 */
int __syscall_openat(int dirfd, const char *path, int flags, ...) {
  (void)dirfd;
  (void)path;
  (void)flags;
  return -30; /* -EPERM */
}

int __syscall_ioctl(int fd, int op, ...) {
  (void)fd;
  (void)op;
  return -38; /* -ENOSYS */
}

int __syscall_mkdirat(int dirfd, const char *path, int mode) {
  (void)dirfd;
  (void)path;
  (void)mode;
  return -38; /* -ENOSYS */
}

int __syscall_fcntl64(int fd, int cmd, ...) {
  (void)fd;
  (void)cmd;
  return -38; /* -ENOSYS */
}

int _gmtime_js(long long t, void *tm) {
  (void)t;
  (void)tm;
  return 0;
}

static int stub_fd_read(int fd, const void *iovs, unsigned long iovs_len,
                        unsigned long *nread) {
  (void)fd;
  (void)iovs;
  (void)iovs_len;
  if (nread) {
    *nread = 0;
  }
  return 8; /* WASI EBADF */
}

/* wasi-libc declares this symbol with
 * __attribute__((import_module("wasi_snapshot_preview1"),
 *                import_name("fd_read"))); defining it here satisfies the
 * wasm import without the wasi_snapshot_preview1 JS package. */
int __wasi_fd_read(int fd, const void *iovs, unsigned long iovs_len,
                   unsigned long *nread) {
  return stub_fd_read(fd, iovs, iovs_len, nread);
}

int fd_read(int fd, const void *iovs, unsigned long iovs_len,
            unsigned long *nread) {
  return stub_fd_read(fd, iovs, iovs_len, nread);
}

void _tzset_js(long *timezone, int *daylight, char *std_name, char *dst_name) {
  (void)timezone;
  (void)daylight;
  (void)std_name;
  (void)dst_name;
}
