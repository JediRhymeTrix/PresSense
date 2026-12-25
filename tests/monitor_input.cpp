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
    for (auto bad : {"11", "0F,0f", "0F0F,11", "00,11", "11,", "01,02,03,04,05,06,07"}) {
        try { (void)input_order(bad); return 13; } catch (const std::runtime_error&) {}
    }
    const auto order = input_order("11,0F,1B");
    const auto cycle = [&](const InputOrder& list, unsigned initial, unsigned check,
                           unsigned expected, bool connected = true) {
        reads = writes = 0;
        return cycle_input(codes, list, [&]() -> std::optional<unsigned> {
            ++reads;
            if (reads == 1) return initial;
            if (reads == 2) return current_input(check);
            return after;
        }, [&](std::uint8_t value) {
            if (!connected) return false;
            ++writes;
            return value == expected;
        });
    };
    after = 0x11;
    if (cycle(order, 27, 27, 17) != InputSwitch::confirmed || writes != 1) return 14;
    after.reset();
    if (cycle(order, 17, 17, 15) != InputSwitch::sent || writes != 1) return 15;
    for (auto bad : {0u, 0x12u, 0x0f0fu}) {
        if (cycle(order, bad, bad, 0) != InputSwitch::unavailable || writes) return 16;
    }
    if (cycle(order, 17, 0x0f0f, 15) != InputSwitch::unavailable || writes || reads != 2) return 21;
    if (cycle(order, 17, 27, 15) != InputSwitch::unavailable || writes) return 17;
    if (cycle({17, 18}, 17, 17, 18) != InputSwitch::unavailable || reads || writes) return 18;
    if (cycle(order, 17, 17, 15, false) != InputSwitch::failed || writes || reads != 2) return 19;
    if (cycle(order, 17, 17, 99) != InputSwitch::failed || writes != 1) return 20;
    const auto routes = advertised_inputs("(vcp(60(0f 11 12 1b 83)))");
    std::optional<unsigned> raw;
    const auto sample_pair = [&](unsigned first, std::optional<unsigned> second) {
        reads = 0;
        return read_current_input(routes, raw, [&]() -> std::optional<unsigned> {
            return ++reads == 1 ? first : second;
        });
    };
    for (unsigned code : {15u, 17u, 18u, 27u}) {
        const auto word = code * 257u;
        if (sample_pair(word, word) != code || raw != word || reads != 2) return 22;
        if (sample_pair(word, {}) || sample_pair(word, code) || sample_pair(word, 0x1010)) return 23;
        if (sample_pair(code, {}) != code || reads != 1) return 24;
    }
    for (unsigned bad : {0u, 1u, 0x1010u, 0x110fu, 0x0f11u, 0x1000fu, 0xffffu, 0x8383u})
        if (sample_pair(bad, bad) || reads != 1) return 25;
    if (advertised_inputs("(vcp(60(0f 0F 11)))")[15]) return 26;
    const auto run = [&](bool cycling, unsigned destination, std::vector<unsigned> values,
                         InputSwitch expected, unsigned count) {
        reads = writes = 0;
        const auto get = [&]() {
            return read_current_input(routes, raw, [&]() -> std::optional<unsigned> {
                if (reads >= values.size()) return {};
                return values[reads++];
            });
        };
        const auto result = cycling ? cycle_input(routes, {15,17}, get, write)
                                    : switch_input(routes, static_cast<std::uint8_t>(destination), get, write);
        return result == expected && writes == count && reads == values.size();
    };
    send_ok = true;
    if (!run(false,15,{0x0f0f,0x0f0f},InputSwitch::unchanged,0) ||
        !run(false,17,{0x0f0f,0x0f0f,0x1111,0x1111},InputSwitch::confirmed,1) ||
        !run(false,17,{0x0f0f,0x0f0f,0x0f0f,0x0f0f},InputSwitch::sent,1) ||
        !run(false,17,{0x0f0f,0x0f0f,0x1111,0x0f0f},InputSwitch::sent,1) ||
        !run(false,17,{0x0f0f,0x1111},InputSwitch::unavailable,0) ||
        !run(false,17,{0x0f0f,0x0f0f},InputSwitch::sent,1) ||
        !run(true,0,{0x0f0f,0x0f0f,0x0f0f,0x0f0f,17},InputSwitch::confirmed,1) ||
        !run(true,0,{0x0f0f,0x0f0f,0x1111,0x1111},InputSwitch::unavailable,0)) return 27;
    std::cout << "Monitor input capability and handoff cases passed\n";
}
