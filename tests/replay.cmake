foreach(case room distance crt)
  if(case STREQUAL "room")
    set(config fast)
  else()
    set(config "${case}")
  endif()
  execute_process(
    COMMAND "${APP}" replay "${FIXTURES}/${case}.replay" "${FIXTURES}/${config}.conf" --trace-fade
    RESULT_VARIABLE status OUTPUT_VARIABLE actual ERROR_VARIABLE stderr)
  file(READ "${FIXTURES}/${case}.expected" expected)
  string(REPLACE "\r\n" "\n" actual "${actual}")
  if(NOT status EQUAL 0 OR NOT actual STREQUAL expected)
    message(FATAL_ERROR "${case} replay exited ${status}\n${stderr}\nExpected:\n${expected}\nActual:\n${actual}")
  endif()
endforeach()

function(check_replay_links case expected)
  execute_process(
    COMMAND "${APP}" replay "${FIXTURES}/${case}.replay" "${FIXTURES}/fast.conf" --telemetry
    RESULT_VARIABLE status OUTPUT_VARIABLE actual ERROR_VARIABLE stderr)
  string(REGEX MATCHALL "PS2 1 [0-9]+ (attached|lost)" links "${actual}")
  if(NOT status EQUAL 0 OR NOT "${links}" STREQUAL "${expected}")
    message(FATAL_ERROR "${case} replay link events diverged: ${status} ${stderr}\nExpected: ${expected}\nActual: ${links}")
  endif()
endfunction()

check_replay_links(room "PS2 1 0 attached;PS2 1 3720 lost")
check_replay_links(link-lifecycle
  "PS2 1 0 attached;PS2 1 10 lost;PS2 1 20 attached;PS2 1 20 lost;PS2 1 20 attached;PS2 1 20 lost;PS2 1 30 attached;PS2 1 31 lost")

execute_process(
  COMMAND "${APP}" replay "${FIXTURES}/room.replay" "${FIXTURES}/invalid.conf"
  RESULT_VARIABLE status OUTPUT_VARIABLE actual ERROR_VARIABLE stderr)
if(NOT status EQUAL 1 OR NOT actual STREQUAL "" OR NOT stderr MATCHES "config line 3")
  message(FATAL_ERROR "Malformed config was not rejected: ${status} ${stderr} ${actual}")
endif()

set(preset "${CMAKE_CURRENT_BINARY_DIR}/generated-preset.conf")
set(input "${CMAKE_CURRENT_BINARY_DIR}/preset-input.txt")
file(REMOVE "${preset}")
file(WRITE "${input}" "6\n101\n99\n1200\n0\n0,120,500,880,1000\ny\n")
execute_process(
  COMMAND "${APP}" presets "${FIXTURES}/fast.conf" "${preset}"
  INPUT_FILE "${input}" RESULT_VARIABLE status OUTPUT_VARIABLE menu ERROR_VARIABLE stderr)
if(NOT status EQUAL 0 OR NOT menu MATCHES "Profile saved")
  message(FATAL_ERROR "Preset menu failed: ${status} ${stderr} ${menu}")
endif()
file(READ "${preset}" actual)
if(NOT actual MATCHES "animation=wave" OR NOT actual MATCHES "effect_intensity=100" OR
   NOT actual MATCHES "effect_black_point=35" OR NOT actual MATCHES "absence_ms=1000" OR
   NOT actual MATCHES "effect_curve=0,120,500,880,1000")
  message(FATAL_ERROR "Preset values were not saved: ${actual}")
endif()
execute_process(COMMAND "${APP}" preview "${preset}"
                RESULT_VARIABLE status OUTPUT_VARIABLE preview ERROR_VARIABLE stderr)
if(NOT status EQUAL 0 OR NOT preview MATCHES "50% through transition")
  message(FATAL_ERROR "Saved preset preview failed: ${status} ${stderr} ${preview}")
endif()
execute_process(
  COMMAND "${APP}" presets "${FIXTURES}/fast.conf" "${preset}"
  INPUT_FILE "${input}" RESULT_VARIABLE status OUTPUT_QUIET ERROR_VARIABLE stderr)
if(NOT status EQUAL 1 OR NOT stderr MATCHES "already exist")
  message(FATAL_ERROR "Preset should refuse overwriting: ${status} ${stderr}")
endif()

execute_process(
  COMMAND "${APP}" replay "${FIXTURES}/room.replay" "${FIXTURES}/actions.conf" --trace-actions
  RESULT_VARIABLE status OUTPUT_VARIABLE trace ERROR_VARIABLE stderr)
string(REGEX MATCHALL "[0-9]+ simulated-lock" locks "${trace}")
list(LENGTH locks lock_count)
if(NOT status EQUAL 0 OR NOT lock_count EQUAL 1 OR
   NOT trace MATCHES "0 idle-display hold" OR
   NOT trace MATCHES "1300 idle-system release" OR
   NOT trace MATCHES "3720 idle-display release")
  message(FATAL_ERROR "Presence action replay diverged: ${status} ${stderr}\n${trace}")
endif()

execute_process(
  COMMAND "${APP}" replay "${FIXTURES}/room.replay" "${FIXTURES}/power.conf" --trace-power
  RESULT_VARIABLE status OUTPUT_VARIABLE trace ERROR_VARIABLE stderr)
string(REGEX MATCHALL "[0-9]+ simulated-display-sleep" sleeps "${trace}")
string(REGEX MATCHALL "[0-9]+ simulated-display-wake" wakes "${trace}")
list(LENGTH sleeps sleep_count)
list(LENGTH wakes wake_count)
if(NOT status EQUAL 0 OR NOT sleep_count EQUAL 2 OR NOT wake_count EQUAL 2 OR
   NOT trace MATCHES "1300 simulated-display-sleep" OR NOT trace MATCHES "1510 simulated-display-wake" OR
   trace MATCHES "shade=")
  message(FATAL_ERROR "Display sleep replay diverged: ${status} ${stderr}\n${trace}")
endif()

execute_process(
  COMMAND "${APP}" replay "${FIXTURES}/room.replay" "${FIXTURES}/fast.conf" --trace-power
  RESULT_VARIABLE status OUTPUT_VARIABLE trace ERROR_VARIABLE stderr)
if(NOT status EQUAL 0 OR trace MATCHES "simulated-display|shade=")
  message(FATAL_ERROR "A migrated shade profile actuated displays: ${status} ${stderr}\n${trace}")
endif()
