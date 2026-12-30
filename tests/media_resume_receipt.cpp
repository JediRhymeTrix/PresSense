#include "media_resume_receipt.hpp"

#include <array>
#include <cstdlib>

using namespace pressense;
using namespace std::chrono_literals;
using Stage = MediaResumeReceipt::Stage;
using State = MediaResumeReceipt::State;

namespace {
void check(bool condition) { if (!condition) std::abort(); }
}

int main() {
    const MediaDeadline now{};
    for (const auto failure : std::array{0, 1, 2, 3, 4, 5}) {
        MediaResumeReceipt receipt(now + 30min);
        check(receipt.seal(true, true, now + 1ms));
        check(receipt.confirmed_return(now + 2ms, now + 100ms));
        const bool eligible = receipt.consume(failure != 1,
            failure == 2 ? State::playing : failure == 4 ? State::uncertain : State::paused,
            failure != 3, now + (failure == 5 ? 100ms : 3ms));
        check(eligible == (failure == 0));
        check(receipt.stage() == Stage::retired);
        check(!receipt.consume(true, State::paused, true, now + 4ms));
    }
    for (const auto failure : std::array{0, 1, 2}) {
        MediaResumeReceipt receipt(now + 1s);
        check(!receipt.seal(failure != 0, failure != 1, now + (failure == 2 ? 1s : 1ms)));
        check(!receipt.confirmed_return(now + 2ms, now + 3ms));
    }
    {
        MediaResumeReceipt receipt(now + 1s);
        check(!receipt.confirmed_return(now + 1ms, now + 4ms));
        check(!receipt.seal(true, true, now + 2ms));
    }
    {
        MediaResumeReceipt receipt(now + 2ms);
        check(receipt.seal(true, true, now));
        check(!receipt.confirmed_return(now + 2ms, now + 3ms));
    }
    {
        MediaResumeReceipt receipt(now + 1s);
        check(receipt.seal(true, true, now));
        receipt.revoke();
        check(!receipt.confirmed_return(now + 1ms, now + 4ms));
    }
}
