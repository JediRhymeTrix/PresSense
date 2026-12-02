"""Apply opt-in Windows-only diagnostic timing hooks to the reviewed source.
Use a disposable worktree; build separately; never use for resource benchmarks.
"""
import argparse, subprocess, sys
from pathlib import Path

BASE='cfdf9b8175aaab317430f83aa3c8905801018aaf'
HELPER=r'''
// Bench-only timing. QPC is a host clock, not a sensor or panel timestamp.
struct BenchSpan {
    const char* name;
    long long start;
    static long long now() noexcept {
        LARGE_INTEGER v{};
        QueryPerformanceCounter(&v);
        return v.QuadPart;
    }
    explicit BenchSpan(const char* event) noexcept : name(event), start(now()) {}
    ~BenchSpan() noexcept {
        const auto end = now();
        LARGE_INTEGER f{};
        QueryPerformanceFrequency(&f);
        std::fprintf(stderr, "PSBENCH %s %lld %lld %lld\n", name, start, end,
                     static_cast<long long>(f.QuadPart));
    }
};
'''
REPLACEMENTS=[
 ('#include <cwchar>','#include <cwchar>\n#include <cstdio>'),
 ('using namespace pressense;','using namespace pressense;\n'+HELPER),
 ('    bool set(bool enabled) {\n        if (!enabled)', '    bool set(bool enabled) {\n        const BenchSpan timing(enabled ? "request_hold" : "request_release");\n        if (!enabled)'),
 ('    bool lock_session() override { return LockWorkStation() != FALSE; }','    bool lock_session() override {\n        const BenchSpan timing("lock_api");\n        return LockWorkStation() != FALSE;\n    }'),
 ('    bool sleep_displays() override {','    bool sleep_displays() override {\n        const BenchSpan timing("sleep_api");'),
 ('    bool wake_displays() override {','    bool wake_displays() override {\n        const BenchSpan timing("wake_api");'),
 ('    bool shade(Shade shade) override {','    bool shade(Shade shade) override {\n        const BenchSpan timing("shade_api");'),
 ('    const auto release = [&] {','    const auto release = [&] {\n        const BenchSpan timing("usb_release");'),
 ('        generation = sensor.connect(GetTickCount64());','        const BenchSpan timing("usb_attached");\n        generation = sensor.connect(GetTickCount64());'),
 ('    const auto feed = [&](std::span<const std::uint8_t> bytes) {','    const auto feed = [&](std::span<const std::uint8_t> bytes) {\n        const BenchSpan timing("feed");'),
 ('            if (const auto sample = sensor.decode(generation, byte)) {','            if (const auto sample = sensor.decode(generation, byte)) {\n                const BenchSpan timing("valid_frame");'),
 ('                    agent.observe(now, *sample);','                    { const BenchSpan policy("policy_observe");\n                      agent.observe(now, *sample); }'),
 ('                    !PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE)) feed(serial->finish());','                    !PeekMessageW(&message, nullptr, 0, 0, PM_NOREMOVE)) {\n                    const BenchSpan timing("read_dispatch");\n                    feed(serial->finish());\n                }'),
]

def transform(src):
    for old,new in REPLACEMENTS:
        if src.count(old)!=1: raise ValueError('Expected one exact source anchor: '+old)
        src=src.replace(old,new,1)
    return src

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--repo',required=True);a=p.parse_args();root=Path(a.repo).resolve()
    def git(*args):return subprocess.check_output(['git','-C',str(root),*args],text=True).strip()
    if git('rev-parse','HEAD')!=BASE:raise SystemExit('Reviewed commit required; re-review hooks for another revision.')
    if git('status','--porcelain','--','src/windows.cpp'):raise SystemExit('Refusing modified windows.cpp.')
    path=root/'src/windows.cpp'; original=path.read_bytes(); newline=b'\r\n' if b'\r\n' in original else b'\n'
    updated=transform(original.decode('utf-8').replace('\r\n','\n'))
    path.write_bytes(updated.replace('\n',newline.decode()).encode('utf-8'))
    print('Diagnostic instrumentation applied; inspect git diff. Build in a separate directory.')
if __name__=='__main__':main()
