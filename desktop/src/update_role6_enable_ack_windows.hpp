#pragma once
#include "update_bootstrap_windows.hpp"
#include <algorithm>

namespace pressense::bootstrap {
using Role6EnableAckFrame=std::array<unsigned char,140>;
inline Role6EnableAckFrame role6_enable_ack_frame(
    const Digest& nonce,const Digest& grant,ChildIdentity issuer,ChildIdentity launcher,ChildIdentity desktop,
    std::uint64_t original_cutoff,std::uint64_t effective,std::uint64_t generation) noexcept {
    Role6EnableAckFrame out{};
    std::copy_n("R6E1",4,out.begin());
    std::copy(nonce.begin(),nonce.end(),out.begin()+4);
    std::copy(grant.begin(),grant.end(),out.begin()+36);
    std::size_t at=68;
    const auto le=[&](std::uint64_t value,unsigned size) noexcept {
        for(unsigned i=0;i<size;++i) out[at++]=static_cast<unsigned char>(value>>(i*8));
    };
    for(const auto& child:{issuer,launcher,desktop}) {le(child.pid,4);le(child.session,4);le(child.creation,8);}
    le(original_cutoff,8);le(effective,8);le(generation,8);
    return out;
}
}
