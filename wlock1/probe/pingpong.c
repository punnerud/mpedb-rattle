// WLOCK1 probe 2: cross-process hand-off latency through a word in a MAP_SHARED file mapping.
// Two processes take turns: each waits until the word is its turn, then passes it on. The waits
// are __ulock_wait(UL_COMPARE_AND_WAIT64_SHARED) (with a wake), a pure spin, or flock on a
// sidecar (the turn passed by unlock/lock, as two writers alternating on today's lock would).
// Build: clang -O2 -o pingpong pingpong.c   Run: ./pingpong <scratch-dir> [rounds]
#include <dlfcn.h>
#include <fcntl.h>
#include <mach/mach_time.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/file.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

#define UL_COMPARE_AND_WAIT64_SHARED 6
#define ULF_NO_ERRNO 0x01000000
typedef int (*ulock_wait_t)(uint32_t, void *, uint64_t, uint32_t);
typedef int (*ulock_wake_t)(uint32_t, void *, uint64_t);

static double ns_per_tick;
static uint64_t now_ns(void) { return (uint64_t)(mach_absolute_time() * ns_per_tick); }
static int cmp(const void *a, const void *b) {
  uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
  return x < y ? -1 : x > y;
}

int main(int argc, char **argv) {
  mach_timebase_info_data_t tb;
  mach_timebase_info(&tb);
  ns_per_tick = (double)tb.numer / tb.denom;
  int rounds = argc > 2 ? atoi(argv[2]) : 2000;
  ulock_wait_t uw = (ulock_wait_t)dlsym(RTLD_DEFAULT, "__ulock_wait");
  ulock_wake_t uk = (ulock_wake_t)dlsym(RTLD_DEFAULT, "__ulock_wake");
  char path[1024];
  snprintf(path, sizeof path, "%s/pingpong.map", argv[1]);
  int fd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0600);
  ftruncate(fd, 16384);
  _Atomic uint64_t *w = mmap(NULL, 16384, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
  for (int mode = 0; mode < 2; mode++) {
    atomic_store(&w[0], 0);
    pid_t c = fork();
    int me = c == 0 ? 1 : 0;  // parent waits for even values, child for odd
    uint64_t *lat = malloc(sizeof(uint64_t) * rounds);
    for (int i = 0; i < rounds; i++) {
      uint64_t want = 2 * (uint64_t)i + me;
      uint64_t t0 = now_ns();
      for (;;) {
        uint64_t v = atomic_load_explicit(&w[0], memory_order_acquire);
        if (v == want) break;
        if (mode == 0) uw(UL_COMPARE_AND_WAIT64_SHARED | ULF_NO_ERRNO, (void *)&w[0], v, 100000);
      }
      lat[i] = now_ns() - t0;
      atomic_store_explicit(&w[0], want + 1, memory_order_release);
      if (mode == 0) uk(UL_COMPARE_AND_WAIT64_SHARED | ULF_NO_ERRNO, (void *)&w[0], 0);
    }
    if (c == 0) _exit(0);
    int st;
    waitpid(c, &st, 0);
    qsort(lat, rounds, sizeof lat[0], cmp);
    printf("%-22s one hand-off (wait for the other side's pass): p50 %7.1f us  p99 %7.1f us\n",
           mode == 0 ? "ulock 64_SHARED" : "spin", lat[rounds / 2] / 1e3, lat[rounds * 99 / 100] / 1e3);
    free(lat);
  }
  // flock alternation: each side holds the lock, passes, re-locks; measures lock latency
  {
    char side[1024];
    snprintf(side, sizeof side, "%s/pingpong.wlock", argv[1]);
    atomic_store(&w[0], 0);
    pid_t c = fork();
    int lfd = open(side, O_RDWR | O_CREAT, 0600);  // own OFD in each process
    int me = c == 0 ? 1 : 0;
    uint64_t *lat = malloc(sizeof(uint64_t) * rounds);
    for (int i = 0; i < rounds; i++) {
      uint64_t want = 2 * (uint64_t)i + me;
      uint64_t t0 = now_ns();
      for (;;) {
        flock(lfd, LOCK_EX);
        if (atomic_load(&w[0]) == want) break;
        flock(lfd, LOCK_UN);
      }
      lat[i] = now_ns() - t0;
      atomic_store(&w[0], want + 1);
      flock(lfd, LOCK_UN);
    }
    if (c == 0) _exit(0);
    int st;
    waitpid(c, &st, 0);
    qsort(lat, rounds, sizeof lat[0], cmp);
    printf("%-22s one hand-off (lock until it is my turn):        p50 %7.1f us  p99 %7.1f us\n",
           "flock", lat[rounds / 2] / 1e3, lat[rounds * 99 / 100] / 1e3);
    unlink(side);
  }
  unlink(path);
  return 0;
}
