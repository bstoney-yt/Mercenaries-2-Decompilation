"""DXGI adapter choice for Xenia: every launch passes --d3d12_adapter=<index of the adapter whose name contains
XENIA_ADAPTER_NAME (default "RTX A2000")>, looked up at launch, never stored.

The index must be counted in the order Xenia sees. xenia_canary.exe exports NvOptimusEnablement and
AmdPowerXpressRequestHighPerformance, so Windows gives it the HIGH PERFORMANCE adapter order. A process without those
exports (Python) gets another order from IDXGIFactory1::EnumAdapters1: on 2026-12-15 Python saw Basic Render, A2000,
P2000 while Xenia saw A2000, P2000. So this asks for the high-performance order explicitly.
`python xenia_adapter.py` prints the index (exit 1 with an error if the adapter is missing); `--list` prints the mapping."""
import ctypes
import ctypes.wintypes as wt
import os
import sys
import uuid

WANT = os.environ.get("XENIA_ADAPTER_NAME", "RTX A2000")


HIGH_PERFORMANCE = 2  # DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE


def describe() -> list[tuple[str, int, int]]:
    """(description, PCI device id, dedicated video memory in MiB) of each adapter, in the order Xenia indexes them."""
    class DESC1(ctypes.Structure):
        _fields_ = [("Description", ctypes.c_wchar * 128), ("ids", ctypes.c_uint * 4), ("mem", ctypes.c_size_t * 3),
                    ("luid_lo", wt.DWORD), ("luid_hi", wt.LONG), ("flags", ctypes.c_uint)]

    def guid(s):
        return (ctypes.c_ubyte * 16).from_buffer_copy(uuid.UUID(s).bytes_le)

    def method(obj, slot, res, *args):
        vt = ctypes.cast(ctypes.cast(obj, ctypes.POINTER(ctypes.c_void_p))[0], ctypes.POINTER(ctypes.c_void_p))
        return ctypes.WINFUNCTYPE(res, ctypes.c_void_p, *args)(vt[slot])

    ptr = ctypes.POINTER(ctypes.c_void_p)
    fac = ctypes.c_void_p()
    factory6, adapter1 = guid("c1b6694f-ff09-44a9-b03c-77900a0a1d17"), guid("29038f61-3839-4626-91fd-086879011a05")
    if ctypes.windll.dxgi.CreateDXGIFactory1(factory6, ctypes.byref(fac)) != 0:
        raise RuntimeError("CreateDXGIFactory1(IDXGIFactory6) failed")
    enum = method(fac, 29, ctypes.c_long, ctypes.c_uint, ctypes.c_int, ctypes.c_void_p, ptr)  # EnumAdapterByGpuPreference
    out = []
    while True:
        a = ctypes.c_void_p()
        if enum(fac, len(out), HIGH_PERFORMANCE, adapter1, ctypes.byref(a)) != 0:
            break
        d = DESC1()
        method(a, 10, ctypes.c_long, ctypes.POINTER(DESC1))(a, ctypes.byref(d))  # GetDesc1
        out.append((d.Description, d.ids[1], d.mem[0] >> 20))
        method(a, 2, ctypes.c_ulong)(a)  # Release
    method(fac, 2, ctypes.c_ulong)(fac)
    return out


def adapters() -> list[str]:
    return [n for n, _, _ in describe()]


def index(want: str = WANT) -> int:
    names = adapters()
    for i, n in enumerate(names):
        if want in n:
            return i
    raise RuntimeError(f"Xenia adapter: no DXGI adapter named '{want}' (found {names}); not launching on another GPU")


if __name__ == "__main__":
    try:
        if "--list" in sys.argv:
            for i, (name, dev, mib) in enumerate(describe()):
                print(f"{i} {name} (device 0x{dev:04X}, {mib} MiB)")
        else:
            print(index())
    except Exception as e:
        print(f"ERROR {e}", file=sys.stderr)
        sys.exit(1)
