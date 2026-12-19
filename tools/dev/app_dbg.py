import os, sys, runpy, traceback, hashlib, time
os.environ.setdefault('CUPY_CACHE_DIR', os.path.expanduser('~/.cache/redcast/cupy'))
import cupy.cuda.compiler as cc
_orig = cc.compile_using_nvrtc
LOG = "/tmp/kernel_compiles.log"
def patched(source, options=(), arch=None, filename='kern.cu', name_expressions=None, log_stream=None, cache_in_memory=False, jitify=False):
    t = time.time()
    r = _orig(source, options, arch, filename, name_expressions, log_stream, cache_in_memory, jitify)
    dt = time.time() - t
    if True:
        stack = [f"{f.filename.split('/')[-1]}:{f.lineno}" for f in traceback.extract_stack()[-9:] if 'nvbroadcast' in f.filename or 'cupyx' in f.filename]
        with open(LOG, "a") as fh:
            fh.write(f"{dt:.2f}s {hashlib.md5(source.encode()).hexdigest()[:8]} {(__import__('re').findall(r'__global__ void (\w+)', source) or ['?'])[0][:70]} | {' > '.join(stack)}\n")
    return r
cc.compile_using_nvrtc = patched
sys.argv = ["nvbroadcast"]
runpy.run_module("nvbroadcast", run_name="__main__")
