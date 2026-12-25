#pragma once
#include <windows.h>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <string>
#include <map>
#include <cstdint>
namespace lab {
inline const auto started=std::chrono::steady_clock::now();
inline std::uint64_t millis() {
    return static_cast<std::uint64_t>(std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now()-started).count());
}
inline const std::filesystem::path& root() {
    static const auto dir=[]{
        wchar_t path[32768]{};
        const auto count=GetModuleFileNameW(nullptr,path,32768);
        if(!count || count>=32768) std::terminate();
        auto p=std::filesystem::path(path).parent_path();
        if (p.filename()==L"camera") p=p.parent_path();
        return p.parent_path()/L"Station";
    }();
    return dir;
}
inline bool valid(const std::string& key) {
    return !key.empty() && key.find_first_not_of("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-")==std::string::npos;
}
struct Entry { std::uint64_t until=0; std::string value; };
inline thread_local std::map<std::string,Entry> cache;
inline std::string get(const std::string& key,const std::string& fallback="") {
    if(!valid(key)) return fallback;
    auto& e=cache[key]; const auto t=millis();
    if(t>=e.until) {
        std::ifstream file(root()/key,std::ios::binary);
        std::string v;
        if (std::getline(file,v) && v.size()<=4096) {
            if (!v.empty() && v.back()=='\r') v.pop_back();
            e.value=v;
        } else e.value.clear();
        e.until=t+25;
    }
    return e.value.empty()?fallback:e.value;
}
inline void set(const std::string& key,const std::string& value){
    if(!valid(key)) return;
    const auto temp=root()/(key+"."+std::to_string(GetCurrentProcessId())+"."+std::to_string(GetCurrentThreadId()));
    { std::ofstream f(temp,std::ios::binary); if(!(f<<value))return; }
    MoveFileExW(temp.c_str(),(root()/key).c_str(),MOVEFILE_REPLACE_EXISTING);
    cache.erase(key);
}
inline void log(const std::string& line){
    std::ofstream f(root()/"events.log",std::ios::app);
    f<<std::to_string(GetTickCount64())+" "+line+"\n";
}
}
