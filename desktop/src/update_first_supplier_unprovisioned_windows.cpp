#include "update_first_supplier_windows.hpp"

namespace pressense::bootstrap {
std::optional<MeasuredFirstStartupSupply> acquire_measured_first_startup(
    const FirstInheritedTransport&) noexcept {
    // Only a separately linked and independently commissioned stock provider
    // may supply the active original. The normal target has no fallback.
    return {};
}
}
