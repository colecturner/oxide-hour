#!/usr/bin/env python3
"""Minimal dlltool replacement for rustc's raw-dylib on x86_64-pc-windows-gnu.

Why: windows-sys 0.61 (through windows-link) declares its imports with
`kind = "raw-dylib"`. On windows-gnu targets rustc builds those import
libraries by running GNU `dlltool` (`-Cdlltool=...`). There is no mingw
toolchain on the build host, and rust-mingw's own dlltool.exe cannot run
under wine because it spawns the GNU assembler `as`, which the component
does not ship. rust-lld in mingw mode also accepts MSVC-style short import
libraries, which are trivial to write, so this script writes those instead.

Reads the .def file rustc writes and emits an archive of COFF short import
objects (the MSVC/LLVM import library format), which rust-lld (ld.lld,
mingw mode) links directly. Accepts the arguments rustc passes:
  -d DEF -D DLL -l OUT -m i386:x86-64 -f --64 --no-leading-underscore
  --temp-prefix X
"""
import struct
import sys


def parse_args(argv):
    opts = {}
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in ("-d", "-D", "-l", "-m", "--temp-prefix", "-f"):
            opts[a] = argv[i + 1] if i + 1 < len(argv) else ""
            i += 2
        else:
            i += 1
    return opts


def parse_def(text):
    exports = []
    in_exports = False
    for raw in text.splitlines():
        line = raw.split(";", 1)[0].strip()
        if not line:
            continue
        upper = line.split()[0].upper()
        if upper == "EXPORTS":
            in_exports = True
            continue
        if upper in ("LIBRARY", "NAME"):
            continue
        if not in_exports:
            continue
        toks = line.split()
        name = toks[0]
        import_name = None
        if "==" in name:
            name, import_name = name.split("==", 1)
        elif "=" in name:
            name, import_name = name.split("=", 1)
        ordinal = 0
        noname = False
        data = False
        rest = toks[1:]
        j = 0
        while j < len(rest):
            t = rest[j]
            if t.startswith("@"):
                num = t[1:] or (rest[j + 1] if j + 1 < len(rest) else "0")
                if not t[1:]:
                    j += 1
                ordinal = int(num)
            elif t.upper() == "NONAME":
                noname = True
            elif t.upper() == "DATA":
                data = True
            j += 1
        exports.append((name, import_name, ordinal, noname, data))
    return exports


def import_object(sym, dll, ordinal, noname, data, import_name):
    # Name type: 0 ordinal, 1 name, 2 noprefix, 3 undecorate, 4 export-as.
    if noname:
        name_type = 0
    elif import_name and import_name != sym:
        name_type = 4
    else:
        name_type = 1
    kind = 1 if data else 0
    payload = sym.encode() + b"\0" + dll.encode() + b"\0"
    if name_type == 4:
        payload += import_name.encode() + b"\0"
    header = struct.pack(
        "<HHHHIIHH", 0, 0xFFFF, 0, 0x8664, 0, len(payload), ordinal,
        kind | (name_type << 2))
    return header + payload


def member_header(name, size):
    h = b"%-16s%-12s%-6s%-6s%-8s%-10s`\n" % (
        name, b"0", b"0", b"0", b"644", str(size).encode())
    assert len(h) == 60
    return h


def build(dll, exports):
    stem = dll.rsplit(".", 1)[0]
    members = []
    for i, (sym, imp, ordinal, noname, data) in enumerate(exports):
        obj = import_object(sym, dll, ordinal, noname, data, imp)
        syms = ["__imp_" + sym] if data else ["__imp_" + sym, sym]
        members.append(("%s_s%05d.o" % (stem, i), obj, syms))

    longnames = b""
    names = []
    for mname, _, _ in members:
        b = mname.encode()
        if len(b) <= 15:
            names.append(b + b"/")
        else:
            names.append(b"/" + str(len(longnames)).encode())
            longnames += b + b"/\n"

    nsyms = sum(len(s) for _, _, s in members)
    strtab = b"".join(s.encode() + b"\0" for _, _, ss in members for s in ss)
    symtab_size = 4 + 4 * nsyms + len(strtab)

    def padded(n):
        return n + (n & 1)

    offset = 8 + 60 + padded(symtab_size)
    if longnames:
        offset += 60 + padded(len(longnames))
    offsets = []
    for _, obj, ss in members:
        offsets.extend([offset] * len(ss))
        offset += 60 + padded(len(obj))

    out = bytearray(b"!<arch>\n")
    symtab = struct.pack(">I", nsyms) + b"".join(
        struct.pack(">I", o) for o in offsets) + strtab
    out += member_header(b"/", len(symtab)) + symtab
    if len(symtab) & 1:
        out += b"\n"
    if longnames:
        out += member_header(b"//", len(longnames)) + longnames
        if len(longnames) & 1:
            out += b"\n"
    for name, (_, obj, _) in zip(names, members):
        out += member_header(name, len(obj)) + obj
        if len(obj) & 1:
            out += b"\n"
    return bytes(out)


def main():
    opts = parse_args(sys.argv[1:])
    if "-d" not in opts or "-l" not in opts or "-D" not in opts:
        sys.stderr.write("dlltool.py: need -d, -D and -l\n")
        return 1
    with open(opts["-d"], encoding="utf-8") as f:
        exports = parse_def(f.read())
    with open(opts["-l"], "wb") as f:
        f.write(build(opts["-D"], exports))
    return 0


if __name__ == "__main__":
    sys.exit(main())
