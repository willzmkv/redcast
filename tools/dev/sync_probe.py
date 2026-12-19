import os, time, sys
import numpy as np
import cupy as cp
from cupyx.scipy import ndimage as cndi

mode = os.environ.get("SYNC", "default")
if mode == "blocking":
    try:
        cp.cuda.runtime.setDeviceFlags(4)  # hipDeviceScheduleBlockingSync
        print("setDeviceFlags(4) ok", flush=True)
    except Exception as e:
        print("setDeviceFlags failed", e, flush=True)

a = cp.asarray(np.random.rand(720, 1280).astype(np.float32))
a8 = (a * 255).astype(cp.uint8)
fp = cp.ones((5, 5), bool)


def work():
    b = cndi.grey_closing(a8, footprint=fp)
    c = cndi.gaussian_filter(b.astype(cp.float32), sigma=2.0, mode="mirror")
    return cp.asnumpy(c)


work()
if mode == "idle":
    t0 = time.time(); c0 = time.process_time(); time.sleep(10)
    print(f"idle: process CPU {(time.process_time()-c0)/(time.time()-t0)*100:.0f}%", flush=True); os._exit(0)
t0 = time.time(); c0 = time.process_time()
n = 0
while time.time() - t0 < 10:
    work(); n += 1
    time.sleep(0.01)
dt = time.time() - t0
print(f"{mode}: {n/dt:.1f} it/s, process CPU {(time.process_time()-c0)/dt*100:.0f}%, per-iter {dt/n*1000:.1f} ms", flush=True)
os._exit(0)
