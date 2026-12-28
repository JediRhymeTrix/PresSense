#pragma once

#include "windows_exact_health.hpp"

// Private authenticated child only. Control: 1 continue, 2 explicit finish,
// otherwise revoke. Sink: exactly 1 admits the event; no transient drops.
// Kind: 1 attached, 2 engineering, 3 finished, 4 lost. Monotonic machine tick;
// only engineering has a payload (the original validated radar envelope).
// The borrowed bytes die when the callback returns. Owner waits for status 0
// AND confirmed child retirement before using the independent holdout stream.
using PressensePrivateHoldoutControl = std::uint32_t (*)(void*);
using PressensePrivateHoldoutEmit = std::uint32_t (*)(
    void*, std::uint64_t epoch, std::uint64_t tick_ms, std::uint32_t kind, const std::uint8_t*, std::uint32_t);
extern "C" std::uint32_t pressense_private_windows_run_exact_holdout(
    void*, PressensePrivateHealthResolve, PressensePrivateHoldoutControl,
    std::uint64_t epoch, PressensePrivateHoldoutEmit) noexcept;
