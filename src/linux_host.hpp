#pragma once

#include "camera_presence.hpp"

namespace pressense {

Millis linux_now();
void linux_block_exit_signals();
int linux_probe();
int linux_ports();

} // namespace pressense
