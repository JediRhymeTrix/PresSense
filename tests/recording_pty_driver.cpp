#include "recording_posix.hpp"

int main(int argc, char** argv) {
    // Deterministic transport boundary: pass the complete synthetic read to
    // Recording once. No dependency on how a PTY splits a single write.
    if (argc == 2 && std::string_view(argv[1]) == "--batch-fixture") {
        std::array<std::uint8_t, 90> batch{};
        if (!std::cin.read(reinterpret_cast<char*>(batch.data()), batch.size())) return 2;
        pressense::Recording recording(std::cout);
        recording.link(0, true);
        recording.ingest(200, batch);
        recording.finish(300);
        return 0;
    }
    if (argc != 2) return 2;
    try {
        return pressense::record_posix([&] { return pressense::open_serial(argv[1]); });
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
