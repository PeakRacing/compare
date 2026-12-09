"""Read exported URIs with the installed Meld GIO, then return GIO-created URIs."""
import configparser
import ctypes as c
from contextlib import nullcontext
import os
from pathlib import Path
import sys


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype = result
    fn.argtypes = args
    return fn


def exchange(libdir, exported, returned, paths):
    def library(name):
        return c.CDLL(str(libdir / f"lib{name}-2.0-0.dll") if os.name == "nt" else f"lib{name}-2.0.so.0")

    gio, glib, gobject = map(library, ("gio", "glib", "gobject"))
    ptr = c.c_void_p
    for_uri = bind(gio, "g_file_new_for_uri", ptr, c.c_char_p)
    for_path = bind(gio, "g_file_new_for_path", ptr, c.c_char_p)
    get_uri = bind(gio, "g_file_get_uri", ptr, ptr)
    read = bind(gio, "g_file_load_contents", c.c_int, ptr, ptr, c.POINTER(ptr),
                c.POINTER(c.c_size_t), ptr, ptr)
    free = bind(glib, "g_free", None, ptr)
    unref = bind(gobject, "g_object_unref", None, ptr)

    ini = configparser.RawConfigParser()
    with exported.open(encoding="utf-8") as source:
        ini.read_file(source)
    uris = ini["Comparison"]["uris"].split(";")
    reverse = []
    for uri, path, expected in zip(uris, paths, [b"ordinary", b"literal"], strict=True):
        file = for_uri(uri.encode("utf-8"))
        buf, size = ptr(), c.c_size_t()
        try:
            if not read(file, None, c.byref(buf), c.byref(size), None, None):
                raise OSError(f"GIO could not open {uri}")
            if c.string_at(buf, size.value) != expected:
                raise ValueError(f"GIO opened the wrong sibling for {uri}")
        finally:
            free(buf)
            unref(file)
        file = for_path(path.encode("utf-8"))
        encoded = get_uri(file)
        try:
            reverse.append(c.string_at(encoded).decode("utf-8"))
        finally:
            free(encoded)
            unref(file)
    ini["Comparison"]["uris"] = ";".join(reverse)
    with returned.open("w", encoding="utf-8") as dest:
        ini.write(dest)


if __name__ == "__main__":
    libdir, exported, returned = map(Path, sys.argv[1:4])
    with os.add_dll_directory(str(libdir)) if os.name == "nt" else nullcontext():
        exchange(libdir, exported, returned, sys.argv[4:])
