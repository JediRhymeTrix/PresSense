#include "update_disposable_supplier_windows.hpp"

namespace pressense::bootstrap {
std::optional<DisposableInheritedSupply> acquire_disposable_inherited_supply(
    const DisposableInheritedTransport&) noexcept {
    return {};
}
}
