#pragma once

#include "windows_exact_health.hpp"

// Authenticated private child callback only; no CLI/stdout or raw serial route.
// Borrowed PS2 bytes are valid only in the callback. Return 1 to accept,
// 2 to drop a frame transiently, otherwise to close; Attached requires 1.
using PressensePrivateTuneEmit = std::uint32_t (*)(void*, const std::uint8_t*, std::uint32_t);
extern "C" std::uint32_t pressense_private_windows_run_exact_tune(
    void*, PressensePrivateHealthResolve, PressensePrivateHealthAllowed,
    std::uint64_t epoch, PressensePrivateTuneEmit) noexcept;
