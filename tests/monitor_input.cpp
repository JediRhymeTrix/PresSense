#include "monitor_input.hpp"

#include <iostream>

int main() {
    using namespace pressense;
    const auto codes = advertised_inputs(
        "(prot(monitor)model(Test(vcp(60(99))))vcp(02 10 60(0f 11 1B) d6(01 04 05))mccs_ver(2.2))");
    if (!codes[0x0f] || !codes[0x11] || !codes[0x1b] || codes[0x99] || codes[0x04]) return 1;
    for (const auto malformed : {"(vcp(60))", "(vcp(60(12) 60(13)))", "(vcp(60(12))",
                                 "(vcp(60(0x12)))", "(vcp(60(12 00)))", "(vcp(60(12))) tail"}) {
        for (const auto supported : advertised_inputs(malformed)) {
            if (supported) return 2;
        }
    }
    bool rejected = false;
    try {
        (void)advertised_inputs("(vcp(60(12");
    } catch (const std::runtime_error&) {
        rejected = true;
    }
    if (!rejected) return 3;
    unsigned reads = 0;
    unsigned writes = 0;
    std::optional<unsigned> current = 0x0f;
    std::optional<unsigned> after = std::nullopt;
    bool send_ok = true;
    const auto read = [&] { ++reads; return reads == 1 ? current : after; };
    const auto write = [&](std::uint8_t value) {
        ++writes;
        return send_ok && value == 0x11;
    };
    if (switch_input(codes, 0x13, read, write) != InputSwitch::unavailable || reads || writes) return 4;
    if (switch_input(codes, 0x0f, read, write) != InputSwitch::unchanged || reads != 1 || writes) return 5;
    reads = 0;
    if (switch_input(codes, 0x11, read, write) != InputSwitch::sent || reads != 2 || writes != 1) return 6;
    reads = writes = 0;
    after = 0x11;
    if (switch_input(codes, 0x11, read, write) != InputSwitch::confirmed || reads != 2 || writes != 1) return 7;
    reads = writes = 0;
    after = 0x0f;
    if (switch_input(codes, 0x11, read, write) != InputSwitch::sent || reads != 2 || writes != 1) return 8;
    reads = writes = 0;
    send_ok = false;
    if (switch_input(codes, 0x11, read, write) != InputSwitch::failed || reads != 1 || writes != 1) return 9;
    reads = writes = 0;
    current = std::nullopt;
    if (switch_input(codes, 0x11, read, write) != InputSwitch::unavailable || reads != 1 || writes) return 10;
    for (const auto raw : {0u, 256u, 0x0f0fu}) {
        reads = writes = 0;
        current = current_input(raw);
        if (switch_input(codes, 0x11, read, write) != InputSwitch::unavailable || reads != 1 || writes) return 11;
    }
    if (current_input(15) != 15u || current_input(255) != 255u) return 12;
    std::cout << "Monitor input capability and handoff cases passed\n";
}
