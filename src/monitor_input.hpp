#pragma once

#include <algorithm>
#include <array>
#include <vector>
#include <charconv>
#include <cctype>
#include <cstdint>
#include <optional>
#include <stdexcept>
#include <string_view>
#include <system_error>

namespace pressense {

using InputCodes = std::array<bool, 256>;

inline std::optional<std::uint8_t> input_code(std::string_view token) {
    unsigned value = 0;
    if (token.size() != 2) return {};
    const auto result = std::from_chars(token.data(), token.data() + token.size(), value, 16);
    if (result.ec != std::errc{} || result.ptr != token.data() + token.size() || value == 0 ||
        value > 255) return {};
    return static_cast<std::uint8_t>(value);
}

// Only recognize standard MCCS feature 0x60 and its explicitly advertised values.
inline InputCodes advertised_inputs(std::string_view raw) {
    const auto space = [](char ch) { return std::isspace(static_cast<unsigned char>(ch)) != 0; };
    const auto skip = [&](std::size_t& i) {
        while (i < raw.size() && space(raw[i])) ++i;
    };
    const auto word = [&](std::size_t& i) {
        const auto start = i;
        while (i < raw.size() && !space(raw[i]) && raw[i] != '(' && raw[i] != ')') ++i;
        return raw.substr(start, i - start);
    };
    const auto group = [&](std::size_t& i) {
        const auto start = ++i;
        unsigned depth = 1;
        while (i < raw.size()) {
            const auto ch = raw[i++];
            if (ch == '(') ++depth;
            if (ch == ')' && --depth == 0) return raw.substr(start, i - start - 1);
        }
        throw std::runtime_error("malformed monitor capabilities");
    };

    InputCodes codes{};
    bool vcp_seen = false;
    std::size_t index = 0;
    skip(index);
    if (index == raw.size() || raw[index++] != '(') return {};
    for (;;) {
        skip(index);
        if (index == raw.size()) return {};
        if (raw[index] == ')') {
            ++index;
            skip(index);
            return index == raw.size() ? codes : InputCodes{};
        }
        const auto key = word(index);
        skip(index);
        if (key.empty() || index == raw.size() || raw[index] != '(') return {};
        if (key != "vcp") {
            (void)group(index);
            continue;
        }
        if (vcp_seen) return {};
        vcp_seen = true;
        ++index;
        bool input_seen = false;
        for (;;) {
            skip(index);
            if (index == raw.size()) return {};
            if (raw[index] == ')') {
                ++index;
                break;
            }
            const auto feature = word(index);
            if (!input_code(feature) && feature != "00") return {};
            skip(index);
            if (feature == "60") {
                if (input_seen) return {};
                input_seen = true;
            }
            if (index == raw.size() || raw[index] != '(') continue;
            const auto values = group(index);
            if (feature != "60") continue;
            for (std::size_t start = 0; start < values.size();) {
                while (start < values.size() && space(values[start])) ++start;
                if (start == values.size()) break;
                auto end = start;
                while (end < values.size() && !space(values[end])) ++end;
                const auto value = input_code(values.substr(start, end - start));
                if (!value || codes[*value]) return {};
                codes[*value] = true;
                start = end;
            }
        }
    }
}

inline std::optional<unsigned> current_input(unsigned value) {
    if (value == 0 || value > 255) return std::nullopt;
    return value;
}

// VCP 60 only. A duplicated selector must repeat exactly on this same handle.
// Never mask arbitrary high bits or use the raw word as a write value.
template<class Sample>
std::optional<unsigned> read_current_input(const InputCodes& advertised,
                                           std::optional<unsigned>& raw, Sample sample) {
    raw = sample();
    if (!raw) return {};
    auto code = current_input(*raw);
    if (!code) {
        const unsigned low = *raw & 0xffu;
        if (*raw != low * 0x101u || !advertised[low] ||
            (low != 0x0f && low != 0x11 && low != 0x12 && low != 0x1b)) return {};
        if (sample() != raw) return {};
        code = low;
    }
    return advertised[*code] ? code : std::nullopt;
}

enum class InputSwitch { unavailable, unchanged, confirmed, sent, failed };

template<class Read, class Write>
InputSwitch switch_input(const InputCodes& advertised, std::uint8_t input, Read read, Write write) {
    if (input == 0 || !advertised[input]) return InputSwitch::unavailable;
    const auto before = read();
    if (!before) return InputSwitch::unavailable;
    if (*before == input) return InputSwitch::unchanged;
    if (!write(input)) return InputSwitch::failed;
    const auto after = read();
    return after && *after == input ? InputSwitch::confirmed : InputSwitch::sent;
}

using InputOrder = std::vector<std::uint8_t>;

inline InputOrder input_order(std::string_view list) {
    InputOrder order;
    for (;;) {
        const auto comma = list.find(',');
        const auto code = input_code(list.substr(0, comma));
        if (!code || order.size() >= 6 || std::find(order.begin(), order.end(), *code) != order.end())
            throw std::runtime_error("use two to six distinct comma-separated hexadecimal input codes");
        order.push_back(*code);
        if (comma == list.npos) break;
        list.remove_prefix(comma + 1);
    }
    if (order.size() < 2) throw std::runtime_error("cycle needs at least two inputs");
    return order;
}

template<class Read, class Write>
InputSwitch cycle_input(const InputCodes& advertised, const InputOrder& order, Read read, Write write) {
    if (order.size() < 2 || order.size() > 6) return InputSwitch::unavailable;
    InputCodes seen{};
    for (auto code : order) {
        if (!code || seen[code] || !advertised[code]) return InputSwitch::unavailable;
        seen[code] = true;
    }
    const auto current = read();
    if (!current) return InputSwitch::unavailable;
    auto position = std::find(order.begin(), order.end(), *current);
    if (position == order.end()) return InputSwitch::unavailable;
    const auto next = ++position == order.end() ? order.front() : *position;
    // Recheck ownership immediately before the guarded write. Never predict the next press.
    const auto stable_read = [&, first = true]() mutable -> std::optional<unsigned> {
        const auto value = read();
        if (first && value != current) return std::nullopt;
        first = false;
        return value;
    };
    return switch_input(advertised, next, stable_read, write);
}

} // namespace pressense
