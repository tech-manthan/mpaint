# The MPaint Flutter plugin for Linux. The engine (libmpaint_ffi.so) is built
# from Rust by tool/build_linux.sh into engine/, and shipped next to the app.
cmake_minimum_required(VERSION 3.10)
set(PROJECT_NAME "mpaint")
project(${PROJECT_NAME} LANGUAGES CXX)

set(PLUGIN_NAME "${PROJECT_NAME}_plugin")

add_library(${PLUGIN_NAME} SHARED "mpaint_plugin.cc")
apply_standard_settings(${PLUGIN_NAME})
set_target_properties(${PLUGIN_NAME} PROPERTIES
  CXX_VISIBILITY_PRESET hidden
  INSTALL_RPATH "$ORIGIN"
  BUILD_RPATH "$ORIGIN")
target_compile_definitions(${PLUGIN_NAME} PRIVATE FLUTTER_PLUGIN_IMPL)
target_include_directories(${PLUGIN_NAME} INTERFACE "${CMAKE_CURRENT_SOURCE_DIR}/include")
target_link_libraries(${PLUGIN_NAME} PRIVATE flutter PkgConfig::GTK ${CMAKE_DL_LIBS})

set(MPAINT_ENGINE "${CMAKE_CURRENT_SOURCE_DIR}/engine/libmpaint_ffi.so")
if(NOT EXISTS "${MPAINT_ENGINE}")
  message(WARNING "MPaint engine not built: run mpaint/tool/build_linux.sh first")
  set(mpaint_bundled_libraries "" PARENT_SCOPE)
else()
  set(mpaint_bundled_libraries "${MPAINT_ENGINE}" PARENT_SCOPE)
endif()
