#pragma once
#include <cstdint>
#include <windows.h>

// Owner-private. Start/service/wait_handle/current/destroy all on the existing
// armed worker thread, never a renderer or IPC entry. Wait handle is borrowed
// only until destroy; the OS callbacks own temporary shared signal references.
namespace pressense::oled_playback {
struct Observer;
// Proof is valid only after all bounded native rows have subscribed in this
// census. A stale removed-session callback cannot verify an invalid census.
struct InventoryProof {
    void begin() noexcept { current_ = false; }
    void complete() noexcept { current_ = true; }
    bool current() const noexcept { return current_; }
private:
    bool current_{};
};
Observer* start() noexcept;
void destroy(Observer*) noexcept;
HANDLE wait_handle(const Observer*) noexcept;
// Consult after the event signals. No playback calls when no event is pending.
// Nonzero is an exact positive version; zero is Unknown / not playing.
std::uint64_t service(Observer*) noexcept;
bool current(const Observer*, std::uint64_t) noexcept;
}

// Private in-process bridge. Creation only on armed owner admission, run only
// on the quarantined service worker. Callback ops: 1 invalidate, 2 snapshot
// dirty version, 3 publish NotPlaying, 4 publish Playing, 5 terminal revoke. Release takes back
// exactly one retained context reference even on rejected start.
extern "C" {
using ps_oled_media_event = std::uint64_t (*)(const void*, unsigned, std::uint64_t) noexcept;
using ps_oled_media_release = void (*)(const void*) noexcept;
HANDLE ps_oled_media_cancel_create() noexcept;
void ps_oled_media_cancel_signal(HANDLE) noexcept;
void ps_oled_media_cancel_close(HANDLE) noexcept;
void ps_oled_media_service(HANDLE cancel, const void* context,
    ps_oled_media_event emit, ps_oled_media_release release) noexcept;
}
