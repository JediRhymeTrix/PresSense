#pragma once
#include "update_bootstrap_windows.hpp"
#include <span>

namespace pressense::bootstrap::disposable_detail {
struct Snapshot final {
    std::array<Handle,10> handles;
    std::vector<unsigned char> grant,bundle;

    static std::optional<Snapshot> capture(std::span<const unsigned char> input_grant,
        std::span<const unsigned char> input_bundle,const std::array<HANDLE,10>& input_handles) {
        if (input_grant.empty() || input_grant.size()>4096 || input_bundle.empty()
            || input_bundle.size()>192*1024) return {};
        Snapshot result;
        for (std::size_t i=0;i<input_handles.size();++i) {
            const auto source=input_handles[i];
            if (!source || reinterpret_cast<INT_PTR>(source)<0) return {};
            HANDLE copy{};
            if (!DuplicateHandle(GetCurrentProcess(),source,GetCurrentProcess(),
                &copy,0,FALSE,DUPLICATE_SAME_ACCESS)) return {};
            result.handles[i]=Handle{copy};
        }
        result.grant.assign(input_grant.begin(),input_grant.end());
        result.bundle.assign(input_bundle.begin(),input_bundle.end());
        return result;
    }
};
}
