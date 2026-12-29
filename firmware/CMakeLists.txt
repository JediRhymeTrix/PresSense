cmake_minimum_required(VERSION 3.16)
set(SUPPORTED_TARGETS esp32s3 esp32c3)
if(NOT DEFINED IDF_TARGET AND NOT DEFINED ENV{IDF_TARGET} AND
   NOT EXISTS "${CMAKE_CURRENT_LIST_DIR}/sdkconfig")
    set(IDF_TARGET esp32s3 CACHE STRING "PresSense bridge default target")
endif()
# The desktop consumes a verified setup index for its own release version.
# Read the same source manifest used by the native helper instead of keeping
# a separate firmware release number that can silently drift.
set(release_manifest "${CMAKE_CURRENT_LIST_DIR}/../desktop/Cargo.toml")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${release_manifest}")
file(STRINGS "${release_manifest}" release_version REGEX "^version = " LIMIT_COUNT 1)
if(NOT release_version MATCHES "^version = \"([0-9]+[.][0-9]+[.][0-9]+([-+][0-9A-Za-z.+-]+)?)\"$")
    message(FATAL_ERROR "Missing or invalid PresSense release version in desktop/Cargo.toml")
endif()
set(PROJECT_VER "${CMAKE_MATCH_1}")
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
set(COMPONENTS main)
project(pressense_bridge)
