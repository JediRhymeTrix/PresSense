#pragma once

#include "developer_events.hpp"

#include <charconv>
#include <string>

namespace pressense::developer {

// This function is for the existing off-thread stdout writer only. Producers
// feed the small scalar payload to the bounded mailbox without serializing it.
[[nodiscard]] inline std::string wire_record(const Record& record, std::uint64_t dropped) {
    if (!record.epoch || !record.sequence) return {};
    std::string line = "PSE1";
    line.reserve(160);
    const auto append = [&](std::string_view text) { line += ' '; line += text; };
    const auto number = [&](std::uint64_t value) {
        char digits[24];
        const auto chars = std::to_chars(digits, digits + sizeof digits, value);
        append(std::string_view(digits, static_cast<std::size_t>(chars.ptr - digits)));
    };
    number(record.epoch);
    number(record.sequence);
    number(record.monotonic_ms);
    number(dropped);
    const auto name = event_name(record.payload);
    if (name.empty()) return {};
    append(name);
    if (const auto* action = std::get_if<WillDispatch>(&record.payload)) {
        const auto kind = action_name(action->action);
        if (kind.empty()) return {};
        append(kind);
        switch (action->trigger) {
        case Trigger::away: append("away"); break;
        case Trigger::returning: append("return"); break;
        case Trigger::recovery: append("recovery"); break;
        case Trigger::early_evidence: append("early_evidence"); break;
        case Trigger::manual: append("manual"); break;
        case Trigger::policy: append("policy"); break;
        default: return {};
        }
        switch (action->scope) {
        case Scope::session: append("session"); break;
        case Scope::scoped_outputs: append("selected"); break;
        case Scope::individual_output: append("output"); break;
        default: return {};
        }
    }
    line += '\n';
    return line;
}

} // namespace pressense::developer
