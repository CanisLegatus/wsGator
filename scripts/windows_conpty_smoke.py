"""Smoke-test the offline archive and inspector using Windows ConPTY."""

import argparse
import codecs
from contextlib import ExitStack, contextmanager
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import time

ROOT = Path(__file__).resolve().parents[1]
COLS, ROWS = 100, 30
TIMEOUT = 10.0
MAX_OUTPUT = 512 * 1024
REPORTS = ("reference-report.json", "regression-report.json")


class Coord(c.Structure):
    _fields_ = [("x", c.c_short), ("y", c.c_short)]


class StartupInfo(c.Structure):
    _fields_ = [
        ("cb", w.DWORD),
        ("reserved", w.LPWSTR), ("desktop", w.LPWSTR), ("title", w.LPWSTR),
        ("x", w.DWORD), ("y", w.DWORD), ("width", w.DWORD), ("height", w.DWORD),
        ("cols", w.DWORD), ("rows", w.DWORD), ("fill", w.DWORD), ("flags", w.DWORD),
        ("show", w.WORD), ("reserved_bytes", w.WORD), ("reserved_data", c.c_void_p),
        ("stdin", w.HANDLE), ("stdout", w.HANDLE), ("stderr", w.HANDLE),
    ]


class StartupInfoEx(c.Structure):
    _fields_ = [("startup", StartupInfo), ("attributes", c.c_void_p)]


class ProcessInfo(c.Structure):
    _fields_ = [
        ("process", w.HANDLE), ("thread", w.HANDLE),
        ("process_id", w.DWORD), ("thread_id", w.DWORD),
    ]


def win_api():
    api = c.WinDLL("kernel32", use_last_error=True)

    def bind(name, result, *args):
        function = getattr(api, name)
        function.restype = result
        function.argtypes = args

    ptr = c.c_void_p
    size = c.c_size_t
    dword, handle, boolean = w.DWORD, w.HANDLE, w.BOOL
    dword_p = c.POINTER(dword)
    bind("CreatePseudoConsole", c.c_long, Coord, handle, handle, dword, c.POINTER(handle))
    bind("ClosePseudoConsole", None, handle)
    bind("InitializeProcThreadAttributeList", boolean, ptr, dword, dword, c.POINTER(size))
    bind("UpdateProcThreadAttribute", boolean, ptr, dword, size, ptr, size, ptr, ptr)
    bind("DeleteProcThreadAttributeList", None, ptr)
    bind("CreateProcessW", boolean, w.LPCWSTR, w.LPWSTR, ptr, ptr, boolean, dword,
         ptr, w.LPCWSTR, c.POINTER(StartupInfoEx), c.POINTER(ProcessInfo))
    bind("CloseHandle", boolean, handle)
    bind("PeekNamedPipe", boolean, handle, ptr, dword, dword_p, dword_p, dword_p)
    bind("WaitForSingleObject", dword, handle, dword)
    bind("GetExitCodeProcess", boolean, handle, dword_p)
    bind("TerminateProcess", boolean, handle, w.UINT)
    return api


def checked(success):
    if not success:
        raise c.WinError(c.get_last_error())


def exited(api, process, milliseconds=0):
    result = api.WaitForSingleObject(process, milliseconds)
    if result == 0:
        return True
    if result == 0x102:  # WAIT_TIMEOUT
        return False
    raise c.WinError(c.get_last_error())


def clean_process(api, info):
    try:
        if info.process and not exited(api, info.process):
            if not api.TerminateProcess(info.process, 1):
                error = c.get_last_error()
                if not exited(api, info.process):
                    raise c.WinError(error)
            if not exited(api, info.process, 5000):
                raise RuntimeError("wsgator.exe did not terminate during cleanup")
    finally:
        if info.thread:
            api.CloseHandle(info.thread)
        if info.process:
            api.CloseHandle(info.process)


def close_console(api, console):
    if console.value is not None:
        # The caller has already closed the pipes, including the output reader.
        closer = Thread(target=api.ClosePseudoConsole, args=(console,), daemon=True)
        closer.start()
        closer.join(5)
        if closer.is_alive():
            raise RuntimeError("ClosePseudoConsole timed out")


def launch(api, console, argv, info):
    size = c.c_size_t()
    api.InitializeProcThreadAttributeList(None, 1, 0, c.byref(size))
    if not size.value:
        raise c.WinError(c.get_last_error())
    storage = c.create_string_buffer(size.value)
    checked(api.InitializeProcThreadAttributeList(storage, 1, 0, c.byref(size)))
    try:
        # PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE takes the HPCON value directly.
        checked(api.UpdateProcThreadAttribute(storage, 0, 0x00020016, console,
                                             c.sizeof(console), None, None))
        startup = StartupInfoEx()
        startup.startup.cb = c.sizeof(startup)
        # Explicit NULL standard handles prevent a redirected CI parent from
        # donating its pipes instead of the pseudoconsole's console handles.
        # https://github.com/microsoft/terminal/issues/11276
        startup.startup.flags = 0x00000100  # STARTF_USESTDHANDLES
        startup.attributes = c.addressof(storage)
        command = c.create_unicode_buffer(subprocess.list2cmdline(argv))
        # EXTENDED_STARTUPINFO_PRESENT, no inherited handles, no shell.
        checked(api.CreateProcessW(argv[0], command, None, None, False, 0x00080000,
                                   None, None, c.byref(startup), c.byref(info)))
    finally:
        api.DeleteProcThreadAttributeList(storage)


@contextmanager
def conpty(argv):
    import msvcrt

    api = win_api()
    console = w.HANDLE()
    info = ProcessInfo()
    with ExitStack() as host, ExitStack() as child_ends:
        host.callback(close_console, api, console)
        input_r, input_w = os.pipe()
        child_ends.callback(os.close, input_r)
        host.callback(os.close, input_w)
        output_r, output_w = os.pipe()
        child_ends.callback(os.close, output_w)
        host.callback(os.close, output_r)
        msvcrt.setmode(input_w, os.O_BINARY)
        msvcrt.setmode(output_r, os.O_BINARY)
        result = api.CreatePseudoConsole(Coord(COLS, ROWS), msvcrt.get_osfhandle(input_r),
                                         msvcrt.get_osfhandle(output_w), 0, c.byref(console))
        if result != 0:
            raise RuntimeError(f"CreatePseudoConsole failed (0x{result & 0xffffffff:08x})")
        host.callback(clean_process, api, info)
        launch(api, console, argv, info)
        child_ends.close()
        output_handle = msvcrt.get_osfhandle(output_r)

        def read():
            available = w.DWORD()
            if not api.PeekNamedPipe(output_handle, None, 0, None, c.byref(available), None):
                error = c.get_last_error()
                if error == 109:  # ERROR_BROKEN_PIPE
                    return None
                raise c.WinError(error)
            return os.read(output_r, min(available.value, 4096)) if available.value else b""

        def send(keys):
            # The entire key sequence is seven bytes, below the pipe's capacity.
            if os.write(input_w, keys) != len(keys):
                raise RuntimeError("short ConPTY input write")

        def status():
            if not exited(api, info.process):
                return None
            code = w.DWORD()
            checked(api.GetExitCodeProcess(info.process, c.byref(code)))
            return code.value

        yield read, send, status


def exercise(read, send, status):
    import pyte

    screen = pyte.Screen(COLS, ROWS)
    stream = pyte.Stream(screen)
    decode = codecs.getincrementaldecoder("utf-8")("replace")
    total = 0

    def pump():
        nonlocal total
        data = read()
        if data:
            total += len(data)
            if total > MAX_OUTPUT:
                raise RuntimeError("ConPTY output exceeded 512 KiB")
            stream.feed(decode.decode(data))
        return data

    def expect(*markers):
        deadline = time.monotonic() + TIMEOUT
        while time.monotonic() < deadline:
            data = pump()
            if status() is not None or data is None:
                raise RuntimeError(f"wsgator exited before displaying {markers!r}")
            display = "\n".join(screen.display)
            if all(marker in display for marker in markers):
                return
            if not data:
                time.sleep(0.02)
        raise RuntimeError(f"timed out waiting for {markers!r}")

    expect("ARCHIVE", *REPORTS)
    send(b"b")
    expect("Base #1")
    send(b"\x1b[B\r")
    expect("OFFLINE INSPECTOR", "52.000", "40.000")
    send(b"2")
    expect("Error group")
    send(b"q")
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        code = status()
        if code is not None:
            if code != 0:
                raise RuntimeError(f"wsgator exited with status {code} after q")
            return
        if not pump():
            time.sleep(0.02)
    raise RuntimeError("wsgator did not exit after q")


def smoke(executable):
    with TemporaryDirectory(prefix="wsgator-conpty-") as directory:
        for name in REPORTS:
            shutil.copyfile(ROOT / "docs" / "examples" / name, Path(directory) / name)
        with conpty([str(executable), "browse", directory]) as terminal:
            exercise(*terminal)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", nargs="?", type=Path,
                        default=ROOT / "target" / "debug" / "wsgator.exe")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("requires native Windows with ConPTY")
    exe = args.exe.resolve()
    if exe.suffix.lower() != ".exe" or not exe.is_file():
        parser.error("expected a built native wsgator.exe")
    try:
        smoke(exe)
    except (ImportError, OSError, RuntimeError) as error:
        parser.exit(1, f"ConPTY smoke failed: {error}\n")
    print("ConPTY smoke passed: archive, baseline, inspector, errors tab, quit.")


if __name__ == "__main__":
    main()
