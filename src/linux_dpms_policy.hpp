#pragma once

#include "camera_presence.hpp"

#include <optional>

namespace pressense {

enum class DpmsMode { on, standby, suspend, off, unknown };
enum class DpmsOwnership { none, requesting_off, asleep, restoring };

struct DpmsState {
    DpmsMode mode = DpmsMode::unknown;
    DpmsOwnership owner = DpmsOwnership::none;
    std::optional<Millis> confirmation;
    bool supported = false;

    bool eligible() const { return supported && mode == DpmsMode::on && owner == DpmsOwnership::none; }
    bool owned() const { return owner != DpmsOwnership::none; }
    bool acknowledge(DpmsMode actual) {
        const auto previous = mode;
        mode = actual;
        if (owner == DpmsOwnership::requesting_off && actual == DpmsMode::off) {
            owner = DpmsOwnership::asleep;
            confirmation.reset();
        }
        if (owner == DpmsOwnership::restoring && previous != DpmsMode::on && actual == DpmsMode::on) clear();
        if (owner == DpmsOwnership::asleep && actual == DpmsMode::on) {
            clear();
            return true;
        }
        return false;
    }
    void request_off(Millis until) {
        owner = DpmsOwnership::requesting_off;
        confirmation = until;
    }
    void restore(Millis until) {
        owner = DpmsOwnership::restoring;
        confirmation = until;
    }
    void clear() {
        owner = DpmsOwnership::none;
        confirmation.reset();
    }
};

} // namespace pressense
