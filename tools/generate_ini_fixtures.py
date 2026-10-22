#!/usr/bin/env python3
"""Run both upstream INI::readLine and XferCRC bodies over test files; require agreement.

Each readLine result and the running INI CRC after it are recorded, as
INI::load would produce them. Requires Python 3 and a GCC/Clang-compatible C++
compiler (CXX, default c++). No game assets, network access, or full engine
build required.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def function(source, signature):
    start = source.index(signature)
    brace = source.index('{', start)
    depth = 1
    end = brace + 1
    while depth:
        depth += (source[end] == '{') - (source[end] == '}')
        end += 1
    return source[start:end]


def snapshot(name):
    for ref in json.loads((ROOT / 'reference/ini.json').read_text()):
        if ref['snapshot'] == name:
            data = (ROOT / 'reference' / name).read_bytes()
            if hashlib.sha256(data).hexdigest() != ref['sha256']:
                raise RuntimeError('Reference hash mismatch: ' + name)
            return data.decode('latin-1')
    raise RuntimeError('Unrecorded snapshot: ' + name)


def cases():
    yield 'empty', b''
    yield 'block', b'GameData\n  MaxCameraHeight = 310.0\nEnd\n'
    yield 'crlf-tabs-comments', (b'Object Foo ; trailing comment\r\n\tSide = America\r\n'
                                 b'; whole-line comment\r\n  Name = "A;B"\r\nEnd\r\n')
    yield 'control-and-high-bytes', bytes(range(1, 32)) + b'\n' + bytes(range(0x7f, 0x100)) + b'\n\x1b[0m\x7f\n'
    yield 'nul-inside-line', b'Before\x00After\nNext\n'
    yield 'no-final-newline', b'Weapon Gun\nEnd'
    yield 'blank-lines', b'\n\n \n\r\n;\n'
    yield 'every-remainder', b''.join(b'abcdefghi'[:n] + b'\n' for n in range(10))
    for length in (1027, 1028, 1029, 2100):
        yield f'long-{length}', bytes(65 + i % 26 for i in range(length)) + b'\nTail\n'
    # Lines straddle the 8192-byte read buffer refill in EA's reader.
    yield 'refill', b''.join(f'  Field{i} = {i * 37 % 1000} ; c\r\n'.encode() for i in range(600))


DRIVER = r'''
int main(int argc, char **argv) {
    for (int a = 1; a < argc; ++a) {
        FILE *f = fopen(argv[a], "rb");
        std::vector<char> data;
        int c;
        while ((c = fgetc(f)) != EOF) data.push_back((char)c);
        fclose(f);
        INI ini;
        ini.open(data);
        XferCRC crc;
        s_xfer = &crc;
        do {
            ini.readLine();
            printf(" %d:%u:%08x", ini.getLineNum(), (unsigned)strlen(ini.m_buffer), crc.getCRC());
        } while (!ini.m_endOfFile);
        printf("\n");
    }
}
'''

COMMON = r'''#include <algorithm>
#include <cstdio>
#include <cstring>
#include <cstdint>
#include <vector>
#include <arpa/inet.h>
typedef int Int;
typedef unsigned int UnsignedInt;
typedef bool Bool;
#define TRUE true
#define FALSE false
#define DEBUG_ASSERTCRASH(...) ((void)0)
#define DEBUG_CRASH(...) ((void)0)
#define FALLTHROUGH [[fallthrough]]
#define htobe(x) htonl(x)
struct AsciiString { const char *str() const { return ""; } };
struct Xfer { virtual void xferUser(void *data, Int size) = 0; virtual ~Xfer() {} };
struct XferCRC : Xfer {
    UnsignedInt m_crc = 0;
    void addCRC(UnsignedInt val);
    void xferImplementation(void *data, Int dataSize);
    UnsignedInt getCRC();
    void xferUser(void *data, Int size) override { xferImplementation(data, size); }
};
static Xfer *s_xfer = nullptr;
enum { INI_MAX_CHARS_PER_LINE = 1028, INI_READ_BUFFER = 8192 };
'''

# EA reads through a File in 8 KiB chunks; the community reads the whole file.
EA_INI = r'''
struct File {
    const std::vector<char> *data; size_t pos = 0;
    Int read(void *out, Int n) {
        size_t count = std::min((size_t)n, data->size() - pos);
        memcpy(out, data->data() + pos, count); pos += count; return (Int)count;
    }
};
struct INI {
    File file, *m_file = &file;
    char m_readBuffer[INI_READ_BUFFER];
    Int m_readBufferNext = 0, m_readBufferUsed = 0;
    char m_buffer[INI_MAX_CHARS_PER_LINE + 1];
    Bool m_endOfFile = false;
    Int m_lineNum = 0;
    AsciiString m_filename;
    void open(const std::vector<char> &data) { file.data = &data; }
    Int getLineNum() { return m_lineNum; }
    void readLine(void);
};
'''

COMMUNITY_INI = r'''
struct INI {
    char *m_readBuffer = nullptr;
    unsigned m_readBufferNext = 0, m_readBufferUsed = 0;
    char m_buffer[INI_MAX_CHARS_PER_LINE + 1];
    Bool m_endOfFile = false;
    Int m_lineNum = 0;
    AsciiString m_filename;
    void open(std::vector<char> &data) { m_readBuffer = data.data(); m_readBufferUsed = data.size(); }
    Int getLineNum() { return m_lineNum; }
    void readLine();
};
'''


def main():
    all_cases = list(cases())
    outputs = []
    with tempfile.TemporaryDirectory() as directory:
        inputs = []
        for index, (_, data) in enumerate(all_cases):
            path = Path(directory) / f'case{index}.ini'
            path.write_bytes(data)
            inputs.append(str(path))
        for name, shim in (('ea', EA_INI), ('community', COMMUNITY_INI)):
            ini = snapshot(f'{name}-INI.cpp')
            xfer = snapshot(f'{name}-XferCRC.cpp')
            unit = COMMON + shim + '\n'.join([
                function(xfer, 'void XferCRC::addCRC('),
                function(xfer, 'void XferCRC::xferImplementation('),
                function(xfer, 'UnsignedInt XferCRC::getCRC('),
                function(ini, 'void INI::readLine('),
            ]) + DRIVER
            cpp = Path(directory) / 'oracle.cpp'
            exe = Path(directory) / 'oracle'
            cpp.write_text(unit, encoding='latin-1')
            # MSVC's char is signed; readLine's `*p>0` test depends on it.
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++17', '-O2', '-fsigned-char',
                            str(cpp), '-o', str(exe)], check=True)
            outputs.append(subprocess.check_output([str(exe)] + inputs).decode())
    if outputs[0] != outputs[1]:
        raise RuntimeError('EA and community INI readers disagree')
    lines = [f'{name} {data.hex() or "-"}{row}'
             for (name, data), row in zip(all_cases, outputs[0].splitlines())]
    fixture = ROOT / 'crates/formats/tests/fixtures/ini_crc.txt'
    fixture.write_text('\n'.join(lines) + '\n')
    print(f'Both upstream readers agree: {len(lines)} files -> {fixture}')


if __name__ == '__main__':
    main()
