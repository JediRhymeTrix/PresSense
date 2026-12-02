cmake_minimum_required(VERSION 3.25)
project(PresSense VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

function(strict_warnings target)
  if(MSVC)
    target_compile_options(${target} PRIVATE /W4 /permissive- /WX)
  else()
    target_compile_options(${target} PRIVATE -Wall -Wextra -Wpedantic -Werror)
  endif()
endfunction()

add_library(presence src/presence.cpp)
target_include_directories(presence PUBLIC src)
strict_warnings(presence)

add_executable(pressense src/main.cpp)
target_link_libraries(pressense PRIVATE presence)
strict_warnings(pressense)
if(WIN32)
  target_sources(pressense PRIVATE src/windows.cpp)
  target_compile_definitions(pressense PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0A00)
  target_link_libraries(pressense PRIVATE user32 gdi32 wtsapi32)
endif()

include(CTest)
if(BUILD_TESTING)
  add_executable(pressense_tests tests/unit.cpp)
  target_link_libraries(pressense_tests PRIVATE presence)
  strict_warnings(pressense_tests)
  add_test(NAME engine COMMAND pressense_tests)
  add_test(NAME replay COMMAND ${CMAKE_COMMAND}
    -DAPP=$<TARGET_FILE:pressense> -DFIXTURES=${CMAKE_CURRENT_SOURCE_DIR}/tests/fixtures
    -P ${CMAKE_CURRENT_SOURCE_DIR}/tests/replay.cmake)
endif()
