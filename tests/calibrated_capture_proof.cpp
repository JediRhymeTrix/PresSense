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

constexpr std::array report{0xf4,0xf3,0xf2,0xf1,0x23,0,1,0xaa,3,0x8c,0,0x3f,0x98,0,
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
        CHECK(reply(current, 7, 103, valid, true) == A::terminate);
    };
    test_wrong("PSH1 01abcdef esp32c3 0.2.0-alpha.13 ready\n", HealthProof::board_mismatch);
    test_wrong("PSH1 01abcdef esp32s3 0.2.0-alpha.12 ready\n", HealthProof::firmware_mismatch);
    test_wrong("PSH1 01abcdef esp32s3 0.2.0-alpha.13 waiting\n", HealthProof::radar_waiting);
    CHECK(reply(capture, 6, 115, valid, true) == A::discard && capture.state() == S::verifying);
    CHECK(reply(capture, 7, 116, "PSH1 deadbeef esp32s3 0.2.0-alpha.13 ready\n", true) == A::discard);
    CHECK(capture.state() == S::verifying);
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

    OwnedCaptureProof wrong_port({"COM9", "COM10", "esp32s3", "0.2.0-alpha.13", 7}, "01abcdef", 100);
    CHECK(!wrong_port.request(7, 100));
    CHECK(reply(wrong_port, 7, 101, valid, true) == A::terminate);
}
