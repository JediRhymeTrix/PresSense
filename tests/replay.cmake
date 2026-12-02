execute_process(
  COMMAND "${APP}" replay "${FIXTURES}/room.replay" "${FIXTURES}/fast.conf" --trace-fade
  RESULT_VARIABLE status OUTPUT_VARIABLE actual ERROR_VARIABLE stderr)
file(READ "${FIXTURES}/room.expected" expected)
string(REPLACE "\r\n" "\n" actual "${actual}")
if(NOT status EQUAL 0 OR NOT actual STREQUAL expected)
  message(FATAL_ERROR "Replay exited ${status}\n${stderr}\nExpected:\n${expected}\nActual:\n${actual}")
endif()

execute_process(
  COMMAND "${APP}" replay "${FIXTURES}/room.replay" "${FIXTURES}/invalid.conf"
  RESULT_VARIABLE status OUTPUT_VARIABLE actual ERROR_VARIABLE stderr)
if(NOT status EQUAL 1 OR NOT actual STREQUAL "" OR NOT stderr MATCHES "config line 3")
  message(FATAL_ERROR "Malformed config was not rejected: ${status} ${stderr} ${actual}")
endif()
