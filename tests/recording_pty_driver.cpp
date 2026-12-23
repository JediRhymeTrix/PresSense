#include "recording_posix.hpp"

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        return pressense::record_posix([&] { return pressense::open_serial(argv[1]); });
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
