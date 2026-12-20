// WLOCK1 probe 3: which process identities change across exec (pid and start time do not)?
// proc_pidinfo(PROC_PIDUNIQIDENTIFIERINFO): p_uniqueid, p_idversion. Build: clang -O2 -o execid execid.c
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <unistd.h>
// private flavor (sys/proc_info_private.h): not in the public SDK header
#define PROC_PIDUNIQIDENTIFIERINFO 17
struct proc_uniqidentifierinfo {
  uint8_t p_uuid[16];
  uint64_t p_uniqueid;
  uint64_t p_puniqueid;
  int32_t p_idversion;
  int32_t p_orig_ppidversion;
  uint64_t p_reserve2;
  uint64_t p_reserve3;
};
static void show(const char *tag) {
  struct proc_uniqidentifierinfo u;
  struct proc_bsdinfo b;
  memset(&u, 0, sizeof u);
  int r = proc_pidinfo(getpid(), PROC_PIDUNIQIDENTIFIERINFO, 0, &u, sizeof u);
  proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &b, sizeof b);
  printf("%-12s pid %d rc %d uniqueid %llu idversion %d start %llu.%06llu\n", tag, getpid(), r,
         (unsigned long long)u.p_uniqueid, u.p_idversion, (unsigned long long)b.pbi_start_tvsec,
         (unsigned long long)b.pbi_start_tvusec);
  fflush(stdout);
}
int main(int argc, char **argv) {
  if (argc > 1) { show("after exec"); return 0; }
  show("before exec");
  execl(argv[0], argv[0], "x", (char *)0);
  return 1;
}
