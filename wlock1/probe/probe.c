// WLOCK1 probe: what do the macOS primitives behind a writer lock cost, and do they work across
// processes? Native, no installs. Build: clang -O2 -o probe probe.c   Run: ./probe <scratch-dir>
//
//  1. cost of one uncontended acquire+release: flock(LOCK_EX)+flock(LOCK_UN) on a sidecar file,
//     a CAS + store on a word in a MAP_SHARED file mapping, a private pthread mutex pair, and the
//     calls a lock word adds on its slow path (proc_pidinfo, __ulock_wake with no waiter);
//  2. does __ulock_wait/__ulock_wake rendezvous ACROSS processes on a MAP_SHARED file mapping,
//     with UL_COMPARE_AND_WAIT64_SHARED (and, for contrast, the private UL_COMPARE_AND_WAIT64)?
//  3. what do kill(pid,0) and proc_pidinfo(PROC_PIDTBSDINFO) say about a zombie (exited, unreaped)?
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <pthread.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/mman.h>
#include <sys/proc_info.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <unistd.h>

#define UL_COMPARE_AND_WAIT64 5
#define UL_COMPARE_AND_WAIT64_SHARED 6
#define ULF_NO_ERRNO 0x01000000

typedef int (*ulock_wait_t)(uint32_t op, void *addr, uint64_t value, uint32_t timeout_us);
typedef int (*ulock_wake_t)(uint32_t op, void *addr, uint64_t wake_value);
static ulock_wait_t ulock_wait;
static ulock_wake_t ulock_wake;

static double ns_per_tick;
static uint64_t now_ns(void) { return (uint64_t)(mach_absolute_time() * ns_per_tick); }

static int cmp_u64(const void *a, const void *b) {
  uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
  return x < y ? -1 : x > y;
}

// batches of `inner` iterations; prints p50/min ns per iteration over `outer` batches
#define TIME(label, inner, outer, body)                                                       \
  do {                                                                                        \
    uint64_t t[outer];                                                                        \
    for (int o = 0; o < (outer); o++) {                                                       \
      uint64_t t0 = now_ns();                                                                 \
      for (int i = 0; i < (inner); i++) { body; }                                             \
      t[o] = now_ns() - t0;                                                                   \
    }                                                                                         \
    qsort(t, (outer), sizeof t[0], cmp_u64);                                                  \
    printf("  %-58s p50 %8.1f ns   min %8.1f ns\n", label, (double)t[(outer) / 2] / (inner), \
           (double)t[0] / (inner));                                                           \
  } while (0)

static int cpu_class(void) {
  extern int pthread_cpu_number_np(size_t *);
  size_t cpu = 999;
  pthread_cpu_number_np(&cpu);
  int ne = 0;
  size_t len = sizeof ne;
  sysctlbyname("hw.perflevel1.logicalcpu", &ne, &len, NULL, 0);
  return cpu < (size_t)ne ? 'E' : 'P';
}

int main(int argc, char **argv) {
  if (argc < 2) { fprintf(stderr, "usage: probe <scratch-dir>\n"); return 2; }
  mach_timebase_info_data_t tb;
  mach_timebase_info(&tb);
  ns_per_tick = (double)tb.numer / tb.denom;
  ulock_wait = (ulock_wait_t)dlsym(RTLD_DEFAULT, "__ulock_wait");
  ulock_wake = (ulock_wake_t)dlsym(RTLD_DEFAULT, "__ulock_wake");
  printf("__ulock_wait %s, __ulock_wake %s, os_sync_wait_on_address %s\n",
         ulock_wait ? "found" : "MISSING", ulock_wake ? "found" : "MISSING",
         dlsym(RTLD_DEFAULT, "os_sync_wait_on_address") ? "found" : "missing");

  char path[1024], side[1024];
  snprintf(path, sizeof path, "%s/probe.map", argv[1]);
  snprintf(side, sizeof side, "%s/probe.wlock", argv[1]);
  int mfd = open(path, O_RDWR | O_CREAT | O_TRUNC, 0600);
  if (mfd < 0 || ftruncate(mfd, 16384) != 0) { perror("map file"); return 1; }
  _Atomic uint64_t *word = mmap(NULL, 16384, PROT_READ | PROT_WRITE, MAP_SHARED, mfd, 0);
  if (word == MAP_FAILED) { perror("mmap"); return 1; }
  int lfd = open(side, O_RDWR | O_CREAT, 0600);
  pthread_mutex_t m;
  pthread_mutexattr_t a;
  pthread_mutexattr_init(&a);
  pthread_mutexattr_settype(&a, PTHREAD_MUTEX_ERRORCHECK);
  pthread_mutex_init(&m, &a);

  printf("\n1. one uncontended acquire+release (core class at start: %c)\n", cpu_class());
  TIME("flock(LOCK_EX) + flock(LOCK_UN), sidecar", 2000, 41,
       { flock(lfd, LOCK_EX); flock(lfd, LOCK_UN); });
  TIME("ERRORCHECK pthread_mutex lock + unlock (private)", 20000, 41,
       { pthread_mutex_lock(&m); pthread_mutex_unlock(&m); });
  uint64_t me = ((uint64_t)getpid() << 32) | 7;
  TIME("CAS 0->me (AcqRel) + store 0 (Release), MAP_SHARED word", 20000, 41, {
    uint64_t z = 0;
    atomic_compare_exchange_strong_explicit(&word[0], &z, me, memory_order_acq_rel,
                                            memory_order_relaxed);
    atomic_store_explicit(&word[0], 0, memory_order_release);
  });
  TIME("CAS + 2 stores + seq_cst fence + load (lock word fast path)", 20000, 41, {
    uint64_t z = 0;
    atomic_compare_exchange_strong_explicit(&word[0], &z, me | 1, memory_order_acq_rel,
                                            memory_order_relaxed);
    atomic_store_explicit(&word[1], 12345, memory_order_relaxed);
    atomic_store_explicit(&word[0], me, memory_order_release);
    atomic_store_explicit(&word[0], 0, memory_order_release);
    atomic_thread_fence(memory_order_seq_cst);
    (void)atomic_load_explicit(&word[2], memory_order_relaxed);
  });
  struct proc_bsdinfo bi;
  TIME("proc_pidinfo(PROC_PIDTBSDINFO) of self", 2000, 41,
       { proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &bi, sizeof bi); });
  TIME("kill(pid, 0) of self", 2000, 41, { kill(getpid(), 0); });
  if (ulock_wake)
    TIME("__ulock_wake(64_SHARED) with no waiter", 2000, 41,
         { ulock_wake(UL_COMPARE_AND_WAIT64_SHARED | ULF_NO_ERRNO, (void *)&word[3], 0); });

  printf("\n2. __ulock_wait/__ulock_wake across processes (MAP_SHARED file mapping)\n");
  if (!ulock_wait || !ulock_wake) {
    printf("  not run: __ulock_* missing\n");
  } else {
    uint32_t ops[2] = {UL_COMPARE_AND_WAIT64_SHARED, UL_COMPARE_AND_WAIT64};
    const char *names[2] = {"UL_COMPARE_AND_WAIT64_SHARED", "UL_COMPARE_AND_WAIT64 (private)"};
    for (int k = 0; k < 2; k++) {
      for (int rep = 0; rep < 5; rep++) {
        atomic_store(&word[4], 0);  // futex word
        atomic_store(&word[5], 0);  // child ready flag
        pid_t c = fork();
        if (c == 0) {  // child: wait on word[4]==0 for up to 2 s; report how it returned
          atomic_store(&word[5], 1);
          uint64_t t0 = now_ns();
          int rc = ulock_wait(ops[k] | ULF_NO_ERRNO, (void *)&word[4], 0, 2000000);
          uint64_t dt = now_ns() - t0;
          atomic_store(&word[6], dt);
          atomic_store(&word[7], (uint64_t)(int64_t)rc);
          _exit(0);
        }
        while (atomic_load(&word[5]) == 0) usleep(100);
        usleep(20000);  // let the child block in the kernel
        atomic_store(&word[4], 1);
        uint64_t tw = now_ns();
        int wr = ulock_wake(ops[k] | ULF_NO_ERRNO, (void *)&word[4], 0);
        int st;
        waitpid(c, &st, 0);
        uint64_t total = now_ns() - tw;
        printf("  %-34s rep %d: wake rc %4d, child wait rc %4lld after %8.3f ms, wake->reap %.3f ms\n",
               names[k], rep, wr, (long long)(int64_t)atomic_load(&word[7]),
               atomic_load(&word[6]) / 1e6, total / 1e6);
      }
    }
    // wake latency, a mapping the two processes map at DIFFERENT addresses: the shared op must
    // key on the object, not the VA
    {
      atomic_store(&word[4], 0);
      atomic_store(&word[5], 0);
      pid_t c = fork();
      if (c == 0) {
        int fd2 = open(path, O_RDWR);
        void *pad = mmap(NULL, 1 << 20, PROT_READ, MAP_PRIVATE | MAP_ANON, -1, 0);  // shift VA
        (void)pad;
        _Atomic uint64_t *w2 = mmap(NULL, 16384, PROT_READ | PROT_WRITE, MAP_SHARED, fd2, 0);
        atomic_store(&w2[8], (uint64_t)(uintptr_t)w2);
        atomic_store(&w2[5], 1);
        uint64_t t0 = now_ns();
        int rc = ulock_wait(UL_COMPARE_AND_WAIT64_SHARED | ULF_NO_ERRNO, (void *)&w2[4], 0, 2000000);
        atomic_store(&w2[6], now_ns() - t0);
        atomic_store(&w2[7], (uint64_t)(int64_t)rc);
        _exit(0);
      }
      while (atomic_load(&word[5]) == 0) usleep(100);
      usleep(20000);
      atomic_store(&word[4], 1);
      int wr = ulock_wake(UL_COMPARE_AND_WAIT64_SHARED | ULF_NO_ERRNO, (void *)&word[4], 0);
      int st;
      waitpid(c, &st, 0);
      printf("  64_SHARED, child's own mmap at %p vs parent %p: wake rc %d, child rc %lld after %.3f ms\n",
             (void *)(uintptr_t)atomic_load(&word[8]), (void *)word, wr,
             (long long)(int64_t)atomic_load(&word[7]), atomic_load(&word[6]) / 1e6);
    }
  }

  printf("\n3. a zombie (child exited, not yet reaped)\n");
  pid_t z = fork();
  if (z == 0) _exit(0);
  usleep(50000);
  int kr = kill(z, 0);
  int ke = errno;
  memset(&bi, 0, sizeof bi);
  int pr = proc_pidinfo(z, PROC_PIDTBSDINFO, 0, &bi, sizeof bi);
  int pe = errno;
  printf("  kill(z,0) = %d (errno %d)   proc_pidinfo = %d of %zu (errno %d) pbi_status %u (SZOMB=%d)\n",
         kr, kr ? ke : 0, pr, sizeof bi, pr == (int)sizeof bi ? 0 : pe, bi.pbi_status, SZOMB);
  struct kinfo_proc kp;
  size_t kl = sizeof kp;
  int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, z};
  memset(&kp, 0, sizeof kp);
  int sr = sysctl(mib, 4, &kp, &kl, NULL, 0);
  printf("  sysctl(KERN_PROC_PID) = %d, len %zu, p_stat %d (SZOMB=%d)\n", sr, kl,
         kl ? kp.kp_proc.p_stat : -1, SZOMB);
  int st;
  waitpid(z, &st, 0);
  kr = kill(z, 0);
  printf("  after reaping: kill(z,0) = %d (errno %d)\n", kr, kr ? errno : 0);
  // a live process: proc_pidinfo of a process of another user (launchd, pid 1)
  pr = proc_pidinfo(1, PROC_PIDTBSDINFO, 0, &bi, sizeof bi);
  printf("  proc_pidinfo(pid 1, another uid) = %d (errno %d), kill(1,0) = %d (errno %d)\n", pr,
         pr == (int)sizeof bi ? 0 : errno, kill(1, 0), errno);
  // does kinfo_proc's start time equal proc_pidinfo's (the stamp mpedb records)?
  {
    struct proc_bsdinfo me_bi;
    proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &me_bi, sizeof me_bi);
    int mib2[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()};
    struct kinfo_proc kq;
    size_t kql = sizeof kq;
    sysctl(mib2, 4, &kq, &kql, NULL, 0);
    printf("  own start: proc_pidinfo %llu.%06llu, kinfo_proc %ld.%06d\n",
           (unsigned long long)me_bi.pbi_start_tvsec, (unsigned long long)me_bi.pbi_start_tvusec,
           (long)kq.kp_proc.p_starttime.tv_sec, (int)kq.kp_proc.p_starttime.tv_usec);
    int mib3[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, 1};
    kql = sizeof kq;
    int r3 = sysctl(mib3, 4, &kq, &kql, NULL, 0);
    printf("  sysctl(KERN_PROC_PID, pid 1 = another uid) = %d, len %zu, p_stat %d\n", r3, kql,
           kq.kp_proc.p_stat);
    int mib4[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, 99999};
    kql = sizeof kq;
    int r4 = sysctl(mib4, 4, &kq, &kql, NULL, 0);
    printf("  sysctl(KERN_PROC_PID, no such pid) = %d, len %zu\n", r4, kql);
    TIME("sysctl(KERN_PROC_PID) of self", 2000, 41, {
      kql = sizeof kq;
      sysctl(mib2, 4, &kq, &kql, NULL, 0);
    });
  }
  unlink(path);
  unlink(side);
  return 0;
}
