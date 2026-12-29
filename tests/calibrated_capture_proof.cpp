#include "calibrated_capture_proof.hpp"
#include <cstdlib>
#include <iostream>
#include <string>
#include <vector>

using namespace pressense::calibrated;
#define CHECK(expression) do { if (!(expression)) { std::cerr << #expression << " failed at line " << __LINE__ << '\n'; std::abort(); } } while (false)
using A = OwnedCaptureProof::Admission;
using S = OwnedCaptureProof::State;
using W = OwnedCaptureProof::WriteStatus;

constexpr std::array<std::uint8_t, 45> report{0xf4,0xf3,0xf2,0xf1,0x23,0,1,0xaa,3,0x8c,0,0x3f,0x98,0,
    0x2d,0x96,0,8,8,2,4,0x3f,0x0a,7,0x14,4,7,1,0,1,0x2d,0x0e,5,7,7,8,6,3,1,0x55,0,0xf8,0xf7,0xf6,0xf5};

A reply(OwnedCaptureProof& capture, std::uint64_t epoch, std::uint64_t now, std::string line,
        bool include_frame = false) {
    std::vector<std::uint8_t> bytes(line.begin(), line.end());
    if (include_frame) for (auto v : report) bytes.push_back(static_cast<std::uint8_t>(v));
    return capture.receive(epoch, now, bytes);
}

int main() {
    auto make = [](std::uint64_t epoch = 7) { return OwnedCaptureProof({"COM9", "COM9", "esp32s3",
        "0.2.0-alpha.13", epoch}, "01abcdef", 100); };
    const std::string valid = "PSH1 01abcdef esp32s3 0.2.0-alpha.13 ready\n";
    auto capture = make();
    CHECK(capture.request(7, 100));
    CHECK(!capture.request(7, 101));
    auto test_wrong = [&](const std::string& line, HealthProof expected) {
        auto current = make();
        CHECK(current.request(7, 100));
        current.service(7, 101, W::complete);
        CHECK(reply(current, 7, 102, line, true) == A::terminate);
        CHECK(current.reported_health() == expected);
        CHECK(current.settled_rejection() == expected);
        CHECK(reply(current, 7, 103, valid, true) == A::terminate);
    };
    test_wrong("PSH1 01abcdef esp32c3 0.2.0-alpha.13 ready\n", HealthProof::board_mismatch);
    test_wrong("PSH1 01abcdef esp32s3 0.2.0-alpha.12 ready\n", HealthProof::firmware_mismatch);
    test_wrong("PSH1 01abcdef esp32s3 0.2.0-alpha.13 waiting\n", HealthProof::radar_waiting);
    CHECK(reply(capture, 6, 115, valid, true) == A::discard && capture.state() == S::verifying);
    CHECK(reply(capture, 7, 116, "PSH1 deadbeef esp32s3 0.2.0-alpha.13 ready\n", true) == A::discard);
    CHECK(capture.state() == S::verifying);
    CHECK(!capture.settled_rejection()); // Wrong nonce, no classified disagreement.
    auto pending_negative = make();
    CHECK(pending_negative.request(7, 100));
    pending_negative.service(7, 101, W::pending);
    CHECK(reply(pending_negative, 7, 102, "PSH1 01abcdef esp32s3 0.2.0-alpha.12 ready\n") == A::terminate);
    CHECK(!pending_negative.settled_rejection()); // Matching nonce is not enough.
    auto late_negative = make();
    CHECK(late_negative.request(7, 100));
    late_negative.service(7, 101, W::complete);
    CHECK(reply(late_negative, 7, 1600, "PSH1 01abcdef esp32s3 0.2.0-alpha.12 ready\n") == A::terminate);
    CHECK(!late_negative.settled_rejection()); // Absolute deadline before parsing.
    CHECK(reply(capture, 7, 125, valid, true) == A::discard);
    CHECK(capture.state() == S::verifying); // Writer has not completed.
    capture.service(7, 130, W::complete);
    CHECK(capture.state() == S::ready);
    CHECK(reply(capture, 6, 131, {}, true) == A::discard);
    CHECK(reply(capture, 7, 129, {}, true) == A::discard);
    CHECK(reply(capture, 7, 131, {}, true) == A::accept);
    capture.retire(7);
    CHECK(reply(capture, 7, 132, {}, true) == A::terminate);
    auto next = make(8);
    CHECK(next.request(8, 100));
    next.service(8, 101, W::complete);
    CHECK(reply(next, 7, 110, valid, true) == A::discard);
    CHECK(reply(next, 8, 111, {}, true) == A::discard);
    CHECK(reply(next, 8, 112, valid, true) == A::discard); // Proof frame never reaches learner.
    CHECK(reply(next, 8, 113, {}, true) == A::accept);

    // Fresh Setup alone can recognize the explicitly evidenced S3 version.
    const auto compatibility_case = [&](bool setup, const char* metadata, S expected, bool legacy) {
        OwnedCaptureProof proof({"COM9", "COM9", "", "0.2.0-alpha.18", 42,
            BoardRule::observe_supported_setup_board, setup}, "01abcdef", 100);
        CHECK(proof.request(42, 100));
        auto line = std::string("PSH1 01abcdef ") + metadata + " ready\n";
        CHECK(reply(proof, 42, 102, line, true) != A::accept);
        CHECK(!proof.verified_alpha13()); // Write not yet settled.
        proof.service(42, 104, W::complete);
        CHECK(proof.state() == expected);
        CHECK(proof.verified_alpha13() == legacy);
    };
    compatibility_case(true, "esp32s3 0.2.0-alpha.13", S::ready, true);
    compatibility_case(true, "esp32s3 0.2.0-alpha.18", S::ready, false);
    compatibility_case(true, "esp32c3 0.2.0-alpha.13", S::rejected, false);
    compatibility_case(true, "esp32s3 0.2.0-alpha.17", S::rejected, false);
    compatibility_case(false, "esp32s3 0.2.0-alpha.13", S::rejected, false);

    // The profile is bound to actual bridge firmware, not the desktop release.
    auto previous_release = OwnedCaptureProof({"COM9", "COM9", "esp32s3",
        "0.2.0-alpha.17", 12}, "01abcdef", 100);
    CHECK(previous_release.request(12, 100));
    previous_release.service(12, 101, W::complete);
    CHECK(reply(previous_release, 12, 102, "PSH1 01abcdef esp32s3 0.2.0-alpha.17 ready\n", true) == A::discard);
    CHECK(reply(previous_release, 12, 103, {}, true) == A::accept);

    auto expired = make();
    CHECK(expired.request(7, 100));
    expired.service(7, 101, W::complete);
    CHECK(reply(expired, 7, 1600, valid, true) == A::terminate);
    auto pending = make();
    CHECK(pending.request(7, 100));
    CHECK(reply(pending, 7, 1599, valid, true) == A::discard);
    pending.service(7, 1600, W::complete);
    CHECK(pending.state() == S::rejected);
    auto failed = make();
    CHECK(failed.request(7, 100));
    failed.service(7, 101, W::failed);
    CHECK(reply(failed, 7, 102, valid, true) == A::terminate);

    auto discover = [](std::string_view required = {}) {
        return OwnedCaptureProof({"COM9", "COM9", required, "0.2.0-alpha.13", 31,
            BoardRule::observe_supported_setup_board}, "01abcdef", 100);
    };
    for (const auto board : {BridgeBoard::esp32c3, BridgeBoard::esp32s3}) {
        auto first_run = discover();
        CHECK(first_run.request(31, 100));
        first_run.service(31, 101, W::complete);
        const auto family = board == BridgeBoard::esp32c3 ? "esp32c3" : "esp32s3";
        const auto line = std::string("PSH1 01abcdef ") + family + " 0.2.0-alpha.13 ready\n";
        CHECK(reply(first_run, 31, 102, line) == A::discard);
        CHECK(first_run.verified_board() == BridgeBoard::unknown); // heartbeat only
        CHECK(reply(first_run, 30, 103, {}, true) == A::discard);
        CHECK(first_run.verified_board() == BridgeBoard::unknown); // stale handle's frame
        CHECK(reply(first_run, 31, 104, {}, true) == A::discard);
        CHECK(first_run.verified_board() == board);
        first_run.retire(31);
        CHECK(first_run.verified_board() == BridgeBoard::unknown);
        CHECK(reply(first_run, 31, 105, line, true) == A::terminate);
    }

    auto unknown_board = discover();
    CHECK(unknown_board.request(31, 100));
    unknown_board.service(31, 101, W::complete);
    CHECK(reply(unknown_board, 31, 102, "PSH1 01abcdef esp32c6 0.2.0-alpha.13 ready\n", true) == A::discard);
    CHECK(unknown_board.verified_board() == BridgeBoard::unknown);
    CHECK(reply(unknown_board, 31, 1600, {}, true) == A::terminate);
    auto wrong_family = discover("esp32c3");
    CHECK(wrong_family.request(31, 100));
    wrong_family.service(31, 101, W::complete);
    CHECK(reply(wrong_family, 31, 102, valid, true) == A::terminate);
    CHECK(wrong_family.reported_health() == HealthProof::board_mismatch);
    auto mismatched_firmware = discover();
    CHECK(mismatched_firmware.request(31, 100));
    mismatched_firmware.service(31, 101, W::complete);
    CHECK(reply(mismatched_firmware, 31, 102, "PSH1 01abcdef esp32c3 0.2.0-alpha.12 ready\n", true) == A::terminate);
    CHECK(mismatched_firmware.reported_health() == HealthProof::firmware_mismatch);
    CHECK(mismatched_firmware.verified_board() == BridgeBoard::unknown);
    OwnedCaptureProof legacy_unknown({"COM9", "COM9", "", "0.2.0-alpha.13", 31}, "01abcdef", 100);
    CHECK(!legacy_unknown.request(31, 100));

    const std::vector<std::uint8_t> frame(report.begin(), report.end());
    FreshSetupRadar fresh(31, 130);
    fresh.receive(31, 130, frame); // proof batch time is not a fresh report
    fresh.receive(30, 131, frame); // other handle cannot contribute
    fresh.receive(31, 132, frame);
    CHECK(!fresh.ready());
    fresh.receive(31, 1630, frame); // expired report cannot contribute
    CHECK(!fresh.ready());
    FreshSetupRadar good_fresh(31, 130);
    good_fresh.receive(31, 131, frame);
    good_fresh.receive(31, 132, frame);
    CHECK(good_fresh.ready());
    good_fresh.retire();
    CHECK(!good_fresh.ready());
    good_fresh.receive(31, 134, frame);
    CHECK(!good_fresh.ready());

    OwnedCaptureProof wrong_port({"COM9", "COM10", "esp32s3", "0.2.0-alpha.13", 7}, "01abcdef", 100);
    CHECK(!wrong_port.request(7, 100));
    CHECK(reply(wrong_port, 7, 101, valid, true) == A::terminate);
}
