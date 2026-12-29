#pragma once
#include <algorithm>
#include <array>
#include <cstdint>
#include <span>

namespace pressense::bootstrap::disposable_ingress {
using Bytes = std::array<unsigned char,32>;
struct Scope {
    Bytes challenge{}, catalog{}, profile{};
    std::uint64_t original_cutoff{}, creation{};
    std::uint32_t pid{}, session{};
};
inline constexpr std::size_t size=4+3*32+8+4+4+8;

template<class T> constexpr T le(std::span<const unsigned char> data) noexcept {
    T value{};
    for(std::size_t i=0;i<sizeof(T);++i) value |= static_cast<T>(data[i]) << (8*i);
    return value;
}

// DWI1 has no path, command, effect, issuer role or renewal control.
constexpr bool matches(std::span<const unsigned char> frame, const Scope& held,
    std::uint64_t cap, std::uint64_t now) noexcept {
    constexpr std::array<unsigned char,4> magic{'D','W','I','1'};
    return frame.size()==size && held.challenge!=Bytes{} && held.catalog!=Bytes{}
        && held.profile!=Bytes{} && held.pid && held.session && held.creation
        && held.original_cutoff && cap && now<(std::min)(cap,held.original_cutoff)
        && std::equal(magic.begin(),magic.end(),frame.begin())
        && std::equal(held.challenge.begin(),held.challenge.end(),frame.begin()+4)
        && std::equal(held.catalog.begin(),held.catalog.end(),frame.begin()+36)
        && std::equal(held.profile.begin(),held.profile.end(),frame.begin()+68)
        && le<std::uint64_t>(frame.subspan(100,8))==held.original_cutoff
        && le<std::uint32_t>(frame.subspan(108,4))==held.pid
        && le<std::uint32_t>(frame.subspan(112,4))==held.session
        && le<std::uint64_t>(frame.subspan(116,8))==held.creation;
}

inline constexpr auto scope_record(const Scope& scope) noexcept {
    std::array<unsigned char,size> frame{};
    std::copy_n("DWI1",4,frame.begin());
    std::copy(scope.challenge.begin(),scope.challenge.end(),frame.begin()+4);
    std::copy(scope.catalog.begin(),scope.catalog.end(),frame.begin()+36);
    std::copy(scope.profile.begin(),scope.profile.end(),frame.begin()+68);
    const auto write=[&](std::size_t offset,auto v) constexpr {
        for(std::size_t i=0;i<sizeof(v);++i)
            frame[offset+i]=static_cast<unsigned char>(v>>(8*i));
    };
    write(100,scope.original_cutoff); write(108,scope.pid); write(112,scope.session); write(116,scope.creation);
    return frame;
}}
