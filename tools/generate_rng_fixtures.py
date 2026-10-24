#!/usr/bin/env python3
"""Compile exact upstream function bodies; require both references to agree.

The float mapping is compiled twice per reference: with SSE, and with the
x87 FPU set as the game's setFPMode sets it (24-bit precision, round to
nearest), and all four builds must agree.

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


REAL_DRIVER = r'''
#include <cstring>
static uint32_t bits(float value) {
    uint32_t b;
    std::memcpy(&b, &value, sizeof b);
    return b;
}
static void row(float lo, float hi) {
    std::cout << bits(lo) << ' ' << bits(hi);
    for (auto word : theGameLogicSeed) std::cout << ' ' << word;
    float value = GetGameLogicRandomValueReal(lo, hi, nullptr, 0);
    std::cout << ' ' << bits(value);
    for (auto word : theGameLogicSeed) std::cout << ' ' << word;
    std::cout << '\n';
}
int main() {
#ifdef X87_PC24
    // setFPMode: precision control 24 bits, round to nearest.
    unsigned short cw;
    __asm__ volatile("fnstcw %0" : "=m"(cw));
    cw = (cw & ~0x0f00) | 0x0000;
    __asm__ volatile("fldcw %0" : : "m"(cw));
#endif
    const float pi = 3.14159265358979323846f;
    const float pairs[][2] = {
        {0.0f, 1.0f}, {-pi / 6, pi / 6}, {0.8f, 1.2f}, {0.2f, 0.4f},
        {-pi, pi}, {0.0f, 2 * pi}, {-1000.0f, 1000.0f}, {3.0f, 100.0f},
        {5.0f, 5.0f}, {10.0f, -10.0f}, {0.001f, 0.002f},
        {-1.0e6f, 1.0e6f}, {0.0f, 1.0e7f}, {-0.5f, 0.0f}
    };
    for (uint32_t base : {0u, 1u, 42u, 0x7fffffffu, 0x80000000u, 0xffffffffu}) {
        seedRandom(base, theGameLogicSeed);
        for (int i = 0; i < 24; ++i)
            for (auto &pair : pairs) row(pair[0], pair[1]);
    }
    // Raw values at the ends of the range, which round up to 2^32.
    uint32_t special[][6] = {
        {0, 0, 0, 0, 0, 0},
        {0xffffffffu, 0xffffffffu, 0xffffffffu, 0xffffffffu, 0xffffffffu, 0xfffffffeu},
        {0, 0, 0, 0, 0xffffffffu, 0xfffffff0u},
        {0, 0, 0, 0, 0x7fffffffu, 0}
    };
    for (auto &state : special) {
        for (int i = 0; i < 6; ++i) theGameLogicSeed[i] = state[i];
        for (int i = 0; i < 8; ++i) {
            row(0.0f, 1.0f);
            row(-pi, pi);
        }
    }
}
'''


def compile_and_run(unit, flags):
    # Signed overflow exists in upstream range mapping. Explicitly model
    # its intended Win32 wrapping instead of relying on host C++ UB.
    with tempfile.TemporaryDirectory() as directory:
        cpp = Path(directory) / 'oracle.cpp'
        exe = Path(directory) / 'oracle'
        cpp.write_text(unit)
        subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++17', '-O2', '-fwrapv', *flags, str(cpp), '-o', str(exe)], check=True)
        return subprocess.check_output([str(exe)])


def main():
    outputs = []
    real_outputs = []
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
        real_unit = unit.replace('#include <iostream>', '#include <iostream>\n#include <cmath>')
        real_unit = real_unit.replace('using Int = int32_t;', 'using Int = int32_t;\nusing Real = float;')
        real_unit += next(line for line in source.splitlines() if line.startswith('static const Real theMultFactor')) + '\n'
        real_unit += function(source, 'Real GetGameLogicRandomValueReal(') + '\n'
        real_unit += REAL_DRIVER
        for flags in ([], ['-mfpmath=387', '-DX87_PC24']):
            real_outputs.append(compile_and_run(real_unit, flags))
        unit += DRIVER
        outputs.append(compile_and_run(unit, []))
    if outputs[0] != outputs[1]:
        raise RuntimeError('EA and community retail-mode oracles disagree')
    if any(output != real_outputs[0] for output in real_outputs):
        raise RuntimeError('Float mapping oracles disagree (EA/community, SSE/x87)')
    fixture = ROOT / 'crates/engine-core/tests/fixtures/rng.txt'
    fixture.write_bytes(outputs[0])
    print(f'Both upstream oracles agree: {len(outputs[0].splitlines())} transitions -> {fixture}')
    fixture = ROOT / 'crates/engine-core/tests/fixtures/rng_real.txt'
    fixture.write_bytes(real_outputs[0])
    print(f'All four float oracles agree: {len(real_outputs[0].splitlines())} transitions -> {fixture}')


if __name__ == '__main__':
    main()
