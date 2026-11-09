#!/usr/bin/env python3
"""Run both upstream INI readers, tokenizers and scanners; require agreement.

Each readLine result and the running INI CRC after it are recorded, as
INI::load would produce them. Token cases replay getNextToken,
getNextSubToken, getNextAsciiString and the scan functions over one line. Requires Python 3 and a GCC/Clang-compatible C++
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


def token_cases():
    """(line, operations): a line starts with strtok(m_buffer, seps), as
    INI::load and initFromINI do, then runs the operations in order; the
    first error ends the line. Numbers stay where MSVC's and glibc's sscanf
    agree: no overflow, inf, nan, hex, or exponent without digits ("2e"),
    which glibc rejects."""
    yield b'Key = value next', 't o o'
    yield b'  =Key==a=b  ', 't t o'
    yield b'Key = "two words" 50%:x  =a', 'q q p c t o'
    yield b'Field R:12 G:0 B:255 A:7', 's:R s:g s:B c c o'
    yield b'Field X:1', 's:Y'
    yield b'Field X', 's:X'
    yield b'Field X:', 's:X'
    yield b'Field a:b:c', 'c c c o'
    yield b'Field plain next', 'a a a'
    yield b'Field "two words" after', 'a a a'
    yield b'Field "one"', 'a a'
    yield b'Field "a b"', 'a a'
    yield b'Field "a  bc" x', 'a a a'
    yield b'Field " word"', 'a a'
    yield b'Field "open ended', 'a a'
    yield b'Field "', 'a a'
    yield b'Field ""', 'a a'
    yield b'Field "x"y" z', 'a a a'
    yield b'Field "=q" r', 'a a'
    yield b'Field', 'a t'
    ints = [b'0', b'-12abc', b'+7', b'2147483647', b'-2147483648', b'4294967295', b'007', b'-0']
    yield b'Field ' + b' '.join(ints), ' '.join('i' * len(ints))
    for bad in (b'x1', b'-', b'+', b'+-1'):
        yield b'Field ' + bad, 'i'
    unsigned = [b'0', b'-1', b'+5', b'4294967295', b'12x']
    yield b'Field ' + b' '.join(unsigned), ' '.join('u' * len(unsigned))
    yield b'Field q', 'u'
    reals = [b'1', b'1.5e2x', b'.25', b'3.', b'-0', b'1e-3', b'0.1', b'16777217', b'16777219',
             b'3.4028235e38', b'1e-45', b'1.17549435e-38', b'123456.789e-2', b'00012.5', b'7f',
             b'+.5', b'-2.5E+1', b'1.5.5', b'0.333333333333333333333', b'5%']
    yield b'Field ' + b' '.join(reals), ' '.join('r' * len(reals))
    for bad in (b'-.e1', b'.', b'e5', b'%'):
        yield b'Field ' + bad, 'r'
    yield b'Field 50% 12.5 10 0.1% 1e1%', 'P P P P P'
    yield b'Field x%', 'P'
    yield b'Field 50% 12.5%x', 'p p'
    yield b'Field yes NO Yes nO', 'b b b b'
    for bad in (b'1', b'true', b'yess'):
        yield b'Field ' + bad, 'b'
    yield b'', 'o t'


TOKEN_DRIVER = r'''
static void show(const char *text) {
    if (!text) { printf(" -"); return; }
    printf(" ");
    if (!*text) printf(".");
    for (; *text; ++text) printf("%02x", (unsigned char)*text);
}
static unsigned bits(Real value) { unsigned out; memcpy(&out, &value, 4); return out; }
int main() {
    static char line[2 * INI_MAX_CHARS_PER_LINE + 2], ops[4096];
    while (scanf("%s %4095[^\n]", line, ops) == 2) {
        INI ini;
        size_t length = strcmp(line, "-") ? strlen(line) / 2 : 0;
        for (size_t i = 0; i < length; ++i)
            sscanf(line + 2 * i, "%2hhx", (unsigned char *)&ini.m_buffer[i]);
        ini.m_buffer[length] = 0;
        show(strtok(ini.m_buffer, ini.getSeps()));
        // Split the operations by hand: strtok's state belongs to the line.
        for (char *op = ops; *op;) {
            char *end = strchr(op, ' ');
            if (end) *end = 0;
            try {
                switch (op[0]) {
                case 't': show(ini.getNextToken(ini.getSeps())); break;
                case 'o': show(ini.getNextTokenOrNull(ini.getSeps())); break;
                case 'c': show(ini.getNextToken(ini.getSepsColon())); break;
                case 'p': show(ini.getNextToken(ini.getSepsPercent())); break;
                case 'q': show(ini.getNextToken(ini.getSepsQuote())); break;
                case 's': show(ini.getNextSubToken(op + 2)); break;
                case 'a': show(ini.getNextAsciiString().str()); break;
                case 'i': printf(" %d", INI::scanInt(ini.getNextToken(ini.getSeps()))); break;
                case 'u': printf(" %u", INI::scanUnsignedInt(ini.getNextToken(ini.getSeps()))); break;
                case 'r': printf(" %08x", bits(INI::scanReal(ini.getNextToken(ini.getSeps())))); break;
                case 'P': printf(" %08x", bits(INI::scanPercentToReal(ini.getNextToken(ini.getSeps())))); break;
                case 'b': printf(" %d", (int)INI::scanBool(ini.getNextToken(ini.getSeps()))); break;
                }
            } catch (...) {
                printf(" !");
                break;
            }
            if (!end) break;
            op = end + 1;
        }
        printf("\n");
    }
}
'''

TOKEN_COMMON = r'''#include <cstdio>
#include <cstring>
#include <strings.h>
typedef int Int;
typedef unsigned int UnsignedInt;
typedef float Real;
typedef bool Bool;
#define TRUE true
#define FALSE false
#define DEBUG_ASSERTCRASH(...) ((void)0)
#define DEBUG_CRASH(...) ((void)0)
#define USE_STD_FROM_CHARS_PARSING 0
#define stricmp strcasecmp
#define ARRAY_SIZE(a) (sizeof(a) / sizeof((a)[0]))
static size_t iron_strlcpy(char *out, const char *in, size_t size) {
    size_t length = strlen(in);
    if (size) { size_t n = length < size - 1 ? length : size - 1; memcpy(out, in, n); out[n] = 0; }
    return length;
}
static size_t iron_strlcat(char *out, const char *in, size_t size) {
    size_t used = strnlen(out, size);
    return used + iron_strlcpy(out + used, in, size - used);
}
#define strlcpy iron_strlcpy
#define strlcat iron_strlcat
enum { INI_MAX_CHARS_PER_LINE = 1028, INI_INVALID_DATA = 1 };
struct AsciiString {
    char text[2 * INI_MAX_CHARS_PER_LINE] = "";
    void set(const char *in) { strcpy(text, in); }
    const char *str() const { return text; }
};
'''

# EA's tokenizer functions are members reading separator members; the
# community's are static with separators in static functions.
EA_TOKEN_INI = r'''
struct INI {
    char m_buffer[INI_MAX_CHARS_PER_LINE + 1];
    const char *m_seps = " \n\r\t=", *m_sepsPercent = " \n\r\t=%%";
    const char *m_sepsColon = " \n\r\t=:", *m_sepsQuote = "\"\n=";
    const char *getSeps() const { return m_seps; }
    const char *getSepsPercent() const { return m_sepsPercent; }
    const char *getSepsColon() const { return m_sepsColon; }
    const char *getSepsQuote() { return m_sepsQuote; }
    const char *getNextToken(const char *seps = NULL);
    const char *getNextTokenOrNull(const char *seps = NULL);
    const char *getNextSubToken(const char *expected);
    AsciiString getNextAsciiString();
    static Int scanInt(const char *token);
    static UnsignedInt scanUnsignedInt(const char *token);
    static Real scanReal(const char *token);
    static Real scanPercentToReal(const char *token);
    static Bool scanBool(const char *token);
};
'''

COMMUNITY_TOKEN_INI = r'''
struct INI {
    char m_buffer[INI_MAX_CHARS_PER_LINE + 1];
    static const char *getSeps() { return " \n\r\t="; }
    static const char *getSepsPercent() { return " \n\r\t=%%"; }
    static const char *getSepsColon() { return " \n\r\t=:"; }
    static const char *getSepsQuote() { return "\"\n="; }
    static const char *getNextToken(const char *seps = getSeps());
    static const char *getNextTokenOrNull(const char *seps = getSeps());
    static const char *getNextSubToken(const char *expected);
    AsciiString getNextAsciiString();
    static Int scanInt(const char *token);
    static UnsignedInt scanUnsignedInt(const char *token);
    static Real scanReal(const char *token);
    static Real scanPercentToReal(const char *token);
    static Bool scanBool(const char *token);
};
'''

TOKEN_FUNCTIONS = ['const char* INI::getNextToken(', 'const char* INI::getNextTokenOrNull(',
                   'const char* INI::getNextSubToken(', 'AsciiString INI::getNextAsciiString(',
                   'Int INI::scanInt(', 'UnsignedInt INI::scanUnsignedInt(', 'Real INI::scanReal(',
                   'Real INI::scanPercentToReal(', 'Bool INI::scanBool(']

PERCENT_FUNCTION = 'Real INI::scanPercentToReal('


def retail_percent_scanner(source):
    """Model the retail binary's `scanPercentToReal`.

    The source divides by 100.0f, but the retail compiler emits a multiply by
    the Real reciprocal 0.01f. The oracle logs the stock
    `HealthBonus_Veteran = 120%` as bits 0x3F999999 (120 * 0.01f); a true
    division gives 0x3F99999A. Both upstream snapshots spell the expression
    `value / 100.0f` (the community one inlines `scanReal(token)`).
    """
    if source.count('/ 100.0f') != 1:
        raise RuntimeError('unexpected scanPercentToReal body: ' + source)
    return source.replace('/ 100.0f', '* 0.01f')


def token_function(ini, signature):
    source = function(ini, signature)
    return retail_percent_scanner(source) if signature == PERCENT_FUNCTION else source


def compile_and_run(directory, unit, args, stdin=None):
    cpp = Path(directory) / 'oracle.cpp'
    exe = Path(directory) / 'oracle'
    cpp.write_text(unit, encoding='latin-1')
    # MSVC's char is signed; readLine's `*p>0` test depends on it.
    subprocess.run([os.environ.get('CXX', 'c++'), '-std=c++17', '-O2', '-fsigned-char',
                    str(cpp), '-o', str(exe)], check=True)
    return subprocess.run([str(exe)] + args, input=stdin, check=True,
                          capture_output=True).stdout.decode()


def token_fixture(directory):
    all_cases = list(token_cases())
    stdin = ''.join(f'{line.hex() or "-"} {ops}\n' for line, ops in all_cases).encode()
    outputs = []
    for name, shim in (('ea', EA_TOKEN_INI), ('community', COMMUNITY_TOKEN_INI)):
        ini = snapshot(f'{name}-INI.cpp')
        unit = TOKEN_COMMON + shim + '\n'.join(token_function(ini, f) for f in TOKEN_FUNCTIONS)
        outputs.append(compile_and_run(directory, unit + TOKEN_DRIVER, [], stdin))
    if outputs[0] != outputs[1]:
        raise RuntimeError('EA and community INI tokenizers disagree')
    rows = outputs[0].splitlines()
    lines = [f'{line.hex() or "-"}|{ops}|{row.strip()}' for (line, ops), row in zip(all_cases, rows)]
    fixture = ROOT / 'crates/formats/tests/fixtures/ini_tokens.txt'
    fixture.write_text('\n'.join(lines) + '\n')
    print(f'Both upstream tokenizers agree: {len(lines)} lines -> {fixture}')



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
            outputs.append(compile_and_run(directory, unit, inputs))
        token_fixture(directory)
    if outputs[0] != outputs[1]:
        raise RuntimeError('EA and community INI readers disagree')
    lines = [f'{name} {data.hex() or "-"}{row}'
             for (name, data), row in zip(all_cases, outputs[0].splitlines())]
    fixture = ROOT / 'crates/formats/tests/fixtures/ini_crc.txt'
    fixture.write_text('\n'.join(lines) + '\n')
    print(f'Both upstream readers agree: {len(lines)} files -> {fixture}')


if __name__ == '__main__':
    main()
