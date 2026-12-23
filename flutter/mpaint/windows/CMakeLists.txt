# The MPaint Flutter plugin for Windows. The engine (mpaint_ffi.dll) is built
# from Rust by tool/build_windows.sh into engine/, and shipped next to the app.
cmake_minimum_required(VERSION 3.14)
set(PROJECT_NAME "mpaint")
project(${PROJECT_NAME} LANGUAGES CXX)

set(PLUGIN_NAME "${PROJECT_NAME}_plugin")

add_library(${PLUGIN_NAME} SHARED
  "mpaint_plugin_c_api.cpp"
  "mpaint_plugin.cpp"
  "mpaint_plugin.h"
)
apply_standard_settings(${PLUGIN_NAME})
set_target_properties(${PLUGIN_NAME} PROPERTIES CXX_VISIBILITY_PRESET hidden)
target_compile_definitions(${PLUGIN_NAME} PRIVATE FLUTTER_PLUGIN_IMPL)
target_include_directories(${PLUGIN_NAME} INTERFACE "${CMAKE_CURRENT_SOURCE_DIR}/include")
target_link_libraries(${PLUGIN_NAME} PRIVATE flutter flutter_wrapper_plugin)

set(MPAINT_ENGINE "${CMAKE_CURRENT_SOURCE_DIR}/engine/mpaint_ffi.dll")
if(NOT EXISTS "${MPAINT_ENGINE}")
  message(WARNING "MPaint engine not built: run mpaint/tool/build_windows.sh first")
  set(mpaint_bundled_libraries "" PARENT_SCOPE)
else()
  set(mpaint_bundled_libraries "${MPAINT_ENGINE}" PARENT_SCOPE)
endif()
