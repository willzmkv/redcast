import os, time
os.environ.setdefault("LD_LIBRARY_PATH", "/opt/rocm/lib")
import numpy as np
import cupy as cp
from cupyx.scipy import ndimage as cndi

print("cupy", cp.__version__, "hip", cp.cuda.runtime.runtimeGetVersion())
props = cp.cuda.runtime.getDeviceProperties(0)
print("device", props["name"], props.get("gcnArchName"))

a = cp.random.rand(720, 1280).astype(cp.float32)
cp.cuda.Stream.null.synchronize()

k = cp.RawKernel(r'''
extern "C" __global__ void sq(const float* x, float* y, int n){
    int i = blockDim.x*blockIdx.x+threadIdx.x; if(i<n) y[i]=x[i]*x[i];}
''', "sq")
y = cp.empty_like(a)
k((3600,), (256,), (a, y, a.size))
print("rawkernel ok", float(cp.abs(y - a * a).max()))

def bench(label, fn, n=50):
    fn(); cp.cuda.Stream.null.synchronize()
    t = time.time()
    for _ in range(n):
        fn()
    cp.cuda.Stream.null.synchronize()
    print(f"{label}: {(time.time()-t)/n*1000:.2f} ms")

a8 = (a * 255).astype(cp.uint8)
ell = cp.asarray(np.ones((5, 5), bool))
for label, fn in [
    ("grey_closing 5", lambda: cndi.grey_closing(a8, footprint=ell)),
    ("gauss", lambda: cndi.gaussian_filter(a, sigma=3.0, mode="mirror")),
    ("fill_holes", lambda: cndi.binary_fill_holes(a8 > 30)),
    ("label", lambda: cndi.label(a8 > 200)),
]:
    try:
        bench(label, fn)
    except Exception as e:
        print(label, "FAIL", type(e).__name__, str(e)[:200])
