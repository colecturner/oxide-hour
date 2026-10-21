#!/usr/bin/env python3
"""Compile exact upstream function bodies; require both references to agree.

Requires Python 3 and a GCC/Clang-compatible C++ compiler (CXX, default c++).
No game assets, network access, or full engine build required.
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


DRIVER = r'''
static void row(int mode, int lo, int hi) {
    std::cout << mode << ' ' << lo << ' ' << hi;
    for (auto word : theGameLogicSeed) std::cout << ' ' << word;
    uint32_t value = mode == 0 ? randomValue(theGameLogicSeed)
        : static_cast<uint32_t>(GetGameLogicRandomValue(lo, hi, nullptr, 0));
    std::cout << ' ' << value;
    for (auto word : theGameLogicSeed) std::cout << ' ' << word;
    std::cout << '\n';
}
int main() {
    for (uint32_t base : {0u, 1u, 42u, 0x7fffffffu, 0x80000000u, 0xffffffffu}) {
        seedRandom(base, theGameLogicSeed);
        for (int i = 0; i < 256; ++i) row(0, 0, 0);
        for (int i = 0; i < 32; ++i) {
            row(1, -100, 100);
            row(1, 7, 7);
            row(1, INT_MIN, INT_MAX);
            row(1, 10, -10);
            row(1, INT_MIN, 0);
        }
    }
    // Force increment rollover and macro-alias carry boundaries.
    uint32_t special[][6] = {
        {0, 0, 0, 0, 0, 0},
        {0xffffffffu, 0xffffffffu, 0xffffffffu, 0xffffffffu, 0xffffffffu, 0xffffffffu},
        {0, 0, 0, 0, 1, 0xffffffffu},
        {0, 0, 0, 0xffffffffu, 0xffffffffu, 1},
        {0, 0, 0, 0, 0, 0xffffffffu}
    };
    for (auto &state : special) {
        for (int i = 0; i < 6; ++i) theGameLogicSeed[i] = state[i];
        for (int i = 0; i < 32; ++i) row(0, 0, 0);
    }
}
'''


def main():
    outputs = []
    for ref in json.loads((ROOT / 'reference/sources.json').read_text()):
        data = (ROOT / 'reference' / (ref['name'] + '-RandomValue.cpp')).read_bytes()
        if hashlib.sha256(data).hexdigest() != ref['sha256']:
            raise RuntimeError('Reference hash mismatch: ' + ref['name'])
        source = data.decode()
        macro = next(line for line in source.splitlines() if line.startswith('#define ADC('))
        unit = '''#include <cstdint>
#include <climits>
#include <iostream>
using UnsignedInt = uint32_t;
using Int = int32_t;
static_assert(sizeof(int) == 4);
static UnsignedInt theGameLogicSeed[6];
#define RETAIL_COMPATIBLE_CRC 1
#define DEBUG_ASSERTCRASH(...) ((void)0)
'''
        unit += macro + '\n'
        for signature in ('static UnsignedInt randomValue(', 'static void seedRandom(', 'Int GetGameLogicRandomValue('):
            unit += function(source, signature) + '\n'
        unit += DRIVER
        with tempfile.TemporaryDirectory() as directory:
            cpp = Path(directory) / 'oracle.cpp'
            exe = Path(directory) / 'oracle'
            cpp.write_text(unit)
            # Signed overflow exists in upstream range mapping. Explicitly model
            # its intended Win32 wrapping instead of relying on host C++ UB.
            subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++17', '-O2', '-fwrapv', str(cpp), '-o', str(exe)], check=True)
            outputs.append(subprocess.check_output([str(exe)]))
    if outputs[0] != outputs[1]:
        raise RuntimeError('EA and community retail-mode oracles disagree')
    fixture = ROOT / 'crates/engine-core/tests/fixtures/rng.txt'
    fixture.write_bytes(outputs[0])
    print(f'Both upstream oracles agree: {len(outputs[0].splitlines())} transitions -> {fixture}')


if __name__ == '__main__':
    main()
