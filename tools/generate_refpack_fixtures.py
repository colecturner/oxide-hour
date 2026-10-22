#!/usr/bin/env python3
"""Decode RefPack streams with both upstream REF_decode bodies; require agreement.

Streams come from EA's REF_encode plus hand-built headers the encoder never
emits. Requires Python 3 and a GCC/Clang-compatible C++ compiler (CXX, default
c++). No game assets, network access, or full engine build required.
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
    for ref in json.loads((ROOT / 'reference/compression.json').read_text()):
        if ref['snapshot'] == name:
            data = (ROOT / 'reference' / name).read_bytes()
            if hashlib.sha256(data).hexdigest() != ref['sha256']:
                raise RuntimeError('Reference hash mismatch: ' + name)
            return data.decode()
    raise RuntimeError('Unrecorded snapshot: ' + name)


def lcg_bytes(seed, count):
    out = bytearray()
    for _ in range(count):
        seed = (seed * 1103515245 + 12345) & 0x7fffffff
        out.append(seed >> 16 & 0xff)
    return bytes(out)


def cases():
    """(name, mode, bytes): mode E encodes then decodes, D decodes as given."""
    block = lcg_bytes(7, 1024)
    text = b'Object AmericaInfantryRanger\r\n  Side = America\r\nEnd\r\n'
    yield 'empty', 'E', b''
    yield 'one-byte', 'E', b'a'
    for size in range(2, 12):
        yield f'random-{size}', 'E', lcg_bytes(size, size)
    yield 'text', 'E', text * 60
    yield 'random-3000', 'E', lcg_bytes(1, 3000)
    yield 'zeros-5000', 'E', bytes(5000)
    # Repeats 21 KiB and 121 KiB back need the four-byte "very int" form.
    yield 'far-repeats', 'E', block + bytes(20 * 1024) + block + bytes(100 * 1024) + block
    yield 'mixed', 'E', b''.join(lcg_bytes(i, 7 * i) + text[: i * 3] for i in range(1, 30))
    # Header variants: 0x11fb/0x91fb carry a skipped compressed-size field,
    # 0x90fb/0x91fb use four-byte sizes. Body: 4 literals, a short-form copy
    # of 3 bytes at distance 4, then end of stream with 2 literals = 9 bytes.
    body = bytes([0xe0]) + b'abcd' + bytes([0x00, 0x03]) + bytes([0xfe]) + b'yz'
    yield 'header-10fb', 'D', bytes([0x10, 0xfb, 0, 0, 9]) + body
    yield 'header-11fb', 'D', bytes([0x11, 0xfb, 0xaa, 0xbb, 0xcc, 0, 0, 9]) + body
    yield 'header-90fb', 'D', bytes([0x90, 0xfb, 0, 0, 0, 9]) + body
    yield 'header-91fb', 'D', bytes([0x91, 0xfb, 1, 2, 3, 4, 0, 0, 0, 9]) + body
    # Overlapping copies: one literal repeated by int and very-int forms.
    yield 'overlap', 'D', (bytes([0x10, 0xfb, 0, 0x01, 0x0a])
                           + bytes([0x81, 0x40, 0x00]) + b'q'  # 1 literal + 5 copies of distance 1
                           + bytes([0xc0, 0x00, 0x00, 0xff])   # 260 copies of distance 1
                           + bytes([0xfc]))                    # end, 0 literals


DRIVER = r'''
#include <cstdio>
#include <cstdint>
#include <vector>
#include <fstream>
#include <iterator>
static unsigned long long fnv(const unsigned char *p, size_t n) {
    unsigned long long h = 14695981039346656037ULL;
    for (size_t i = 0; i < n; ++i) { h ^= p[i]; h *= 1099511628211ULL; }
    return h;
}
int main(int argc, char **argv) {
    for (int a = 1; a < argc; ++a) {
        std::ifstream in(argv[a], std::ios::binary);
        std::vector<unsigned char> data((std::istreambuf_iterator<char>(in)), {});
        char mode = data[0];
        std::vector<unsigned char> raw(data.begin() + 1, data.end());
        std::vector<unsigned char> stream;
        if (mode == 'E') {
            std::vector<unsigned char> padded(raw);
            padded.resize(raw.size() + 16, 0);   // encoder hashes past the end
            stream.resize(raw.size() * 2 + 64);
            stream.resize(REF_encode(stream.data(), padded.data(), (int)raw.size(), 0));
        } else {
            stream = raw;
        }
        stream.resize(stream.size() + 16, 0);   // decoder reads unchecked
        std::vector<unsigned char> out(1 << 20, 0);
        int consumed = 0;
        int ulen = REF_decode(out.data(), stream.data(), &consumed);
        if (mode == 'E' && (ulen != (int)raw.size() || !std::equal(raw.begin(), raw.end(), out.begin())))
            return 2;
        stream.resize(stream.size() - 16);
        for (unsigned char c : stream) std::printf("%02x", c);
        if (stream.empty()) std::printf("-");
        std::printf(" %d %d %016llx\n", ulen, consumed, fnv(out.data(), ulen));
    }
}
'''

# Stand-ins for gimex.h and refcodex.h definitions used by the extracted code.
SHIM = '''#include <cstring>
#include <cstdlib>
#define GCALL
#define galloc malloc
#define gfree free
#define qmin(a,b) ((a)<(b)?(a):(b))
#define qmax(a,b) ((a)>(b)?(a):(b))
static inline void gputm(void *dst, unsigned int data, int bytes) {
    for (int i = 0; i < bytes; ++i)
        ((unsigned char *)dst)[i] = (unsigned char)(data >> (8 * (bytes - 1 - i)));
}
'''


def main():
    encoder = snapshot('ea-refencode.cpp')
    hash_macro = next(line for line in encoder.splitlines() if line.startswith('#define HASH('))
    encode = '\n'.join([hash_macro] + [function(encoder, s) for s in (
        'static unsigned int matchlen(', 'static int refcompress(', 'int GCALL REF_encode(')])
    all_cases = list(cases())
    outputs = []
    with tempfile.TemporaryDirectory() as directory:
        inputs = []
        for index, (_, mode, data) in enumerate(all_cases):
            path = Path(directory) / f'case{index}.bin'
            path.write_bytes(mode.encode() + data)
            inputs.append(str(path))
        for name in ('ea-refdecode.cpp', 'community-refdecode.cpp'):
            decode = function(snapshot(name), 'int GCALL REF_decode(')
            cpp = Path(directory) / 'oracle.cpp'
            exe = Path(directory) / 'oracle'
            cpp.write_text(SHIM + encode + '\n' + decode + '\n' + DRIVER)
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++17', '-O2', str(cpp), '-o', str(exe)], check=True)
            outputs.append(subprocess.check_output([str(exe)] + inputs).decode())
    if outputs[0] != outputs[1]:
        raise RuntimeError('EA and community RefPack decoders disagree')
    lines = [f'{name} {row}' for (name, _, _), row in zip(all_cases, outputs[0].splitlines())]
    fixture = ROOT / 'crates/formats/tests/fixtures/refpack.txt'
    fixture.parent.mkdir(exist_ok=True)
    fixture.write_text('\n'.join(lines) + '\n')
    print(f'Both upstream decoders agree: {len(lines)} streams -> {fixture}')


if __name__ == '__main__':
    main()
