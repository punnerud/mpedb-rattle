# WLOCK1 probe 4: does a waiting flock(LOCK_EX) hold back a new LOCK_SH (writer preference)? On macOS
# it does not (measured): a WLOCK1 process attaching while an FLD-2 writer waits still gets LOCK_SH.
#   python3 -I flockpref.py <scratch file>
import fcntl, os, sys, time, subprocess
p = sys.argv[1]
open(p, "a").close()
a = open(p); fcntl.flock(a, fcntl.LOCK_SH)                      # A: a WLOCK1 process, attached
b = subprocess.Popen([sys.executable, "-I", "-c",
    "import fcntl,sys,time; f=open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_EX); print('B got EX', flush=True); time.sleep(0.2)", p],
    stdout=subprocess.PIPE, text=True)                            # B: an FLD-2 writer, now waiting
time.sleep(0.3)
c = open(p)
try:
    fcntl.flock(c, fcntl.LOCK_SH | fcntl.LOCK_NB); print("C: LOCK_SH granted while B waits for LOCK_EX")
except BlockingIOError:
    print("C: LOCK_SH REFUSED while B waits (writer preference)")
fcntl.flock(a, fcntl.LOCK_UN); fcntl.flock(c, fcntl.LOCK_UN); a.close(); c.close()
print(b.communicate(timeout=5)[0].strip())
