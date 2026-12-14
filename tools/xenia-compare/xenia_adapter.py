"""DXGI adapter choice for Xenia (VM fix 2026-12-14). Xenia's default d3d12_adapter = -1 takes DXGI index 0, and since
2026-12-13 index 0 is the Quadro P2000 (GPU 0, gpu0.lock, the merge queue's runs), not the RTX A2000 that gpu.lock covers.
So every launch passes --d3d12_adapter=<index of the adapter named XENIA_ADAPTER_NAME (default "RTX A2000")>, found at launch.
`python xenia_adapter.py` prints the index (exit 1 with an error if the adapter is missing)."""
import ctypes
import ctypes.wintypes as wt
import os
import sys

WANT = os.environ.get("XENIA_ADAPTER_NAME", "RTX A2000")


def adapters() -> list[str]:
    """DXGI adapter descriptions in IDXGIFactory1::EnumAdapters1 order (the order Xenia's d3d12_adapter indexes)."""
    class LUID(ctypes.Structure):
        _fields_ = [("lo", wt.DWORD), ("hi", wt.LONG)]

    class DESC1(ctypes.Structure):
        _fields_ = [("Description", ctypes.c_wchar * 128), ("ids", ctypes.c_uint * 4), ("mem", ctypes.c_size_t * 3),
                    ("luid", LUID), ("flags", ctypes.c_uint)]

    class GUID(ctypes.Structure):
        _fields_ = [("a", ctypes.c_ulong), ("b", ctypes.c_ushort), ("c", ctypes.c_ushort), ("d", ctypes.c_ubyte * 8)]

    iid = GUID(0x770AAE78, 0xF26F, 0x4DBA, (ctypes.c_ubyte * 8)(0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87))
    fac = ctypes.c_void_p()
    if ctypes.windll.dxgi.CreateDXGIFactory1(ctypes.byref(iid), ctypes.byref(fac)) != 0:
        raise RuntimeError("CreateDXGIFactory1 failed")
    vt = lambda o: ctypes.cast(ctypes.cast(o, ctypes.POINTER(ctypes.c_void_p))[0], ctypes.POINTER(ctypes.c_void_p))
    enum = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.c_uint, ctypes.POINTER(ctypes.c_void_p))(vt(fac)[12])
    out = []
    while True:
        a = ctypes.c_void_p()
        if enum(fac, len(out), ctypes.byref(a)) != 0:
            break
        d = DESC1()
        ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, ctypes.POINTER(DESC1))(vt(a)[10])(a, ctypes.byref(d))
        out.append(d.Description)
        ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(vt(a)[2])(a)
    ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(vt(fac)[2])(fac)
    return out


def index(want: str = WANT) -> int:
    names = adapters()
    for i, n in enumerate(names):
        if want in n:
            return i
    raise RuntimeError(f"Xenia adapter: no DXGI adapter named '{want}' (found {names}); not launching on another GPU")


if __name__ == "__main__":
    try:
        print(index())
    except Exception as e:
        print(f"ERROR {e}", file=sys.stderr)
        sys.exit(1)
