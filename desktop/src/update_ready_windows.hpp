#pragma once
#include "update_bootstrap_windows.hpp"

namespace pressense::bootstrap {
// Transport only. Caller owns actual authenticated enrollment, exact
// profiled writer, prior-owner quiescence and durable AwaitingReady.
struct ReadyScope {
    Digest install, slot, build, profile;
    std::uint64_t consent;
    bool operator==(const ReadyScope&) const = default;
};
class ReadyObservation {
public:
    ReadyObservation(ReadyObservation&&) = default;
    ReadyObservation& operator=(ReadyObservation&&) = delete;
    ReadyObservation(const ReadyObservation&) = delete;
    bool same_live_child(HANDLE, const ReadyScope&) const noexcept;
private:
    friend class ReadyPipe;
    ReadyObservation(ChildIdentity identity, ReadyScope scope, Digest challenge) noexcept
        : identity_(identity), scope_(scope), challenge_(challenge) {}
    ChildIdentity identity_;
    ReadyScope scope_;
    // The nonzero per-launch nonce is not exposed to renderer, telemetry, or logs.
    Digest challenge_;
};
using ReadyCurrent = bool (*)(void*) noexcept;
class ReadyPipe {
public:
    static std::optional<ReadyPipe> create() noexcept;
    HANDLE child_input() const noexcept { return input_child_.value; }
    HANDLE child_output() const noexcept { return output_child_.value; }
    // Call with the actual CreateProcess result from the one suspended,
    // atomic Job + explicit HANDLE_LIST launch using exactly these endpoints.
    // A returned observation is not authority to publish the version pointer.
    std::optional<ReadyObservation> observe(const HeldInstallation&, const PROCESS_INFORMATION&,
        HANDLE job, DWORD session, const ReadyScope&, std::uint64_t cutoff, ReadyCurrent, void*) noexcept;
    bool exchange(const HeldInstallation& held, const PROCESS_INFORMATION& process, HANDLE job, DWORD session,
        const ReadyScope& scope, std::uint64_t cutoff, ReadyCurrent guard, void* context) noexcept {
        return observe(held, process, job, session, scope, cutoff, guard, context).has_value();
    }
private:
    Handle input_, input_child_, output_, output_child_;
    bool used_{};
};
#ifdef PRESSENSE_READY_INERT_FIXTURE
// A child-side transport responder is deliberately not exposed to product
// entrypoints. The injected predicate represents all independently validated
// local readiness; the wire challenge is not a source of trust.
bool fixture_reply_ready(HANDLE input, HANDLE output, const ReadyScope&, bool corrupt, bool trailing) noexcept;
#endif
}
