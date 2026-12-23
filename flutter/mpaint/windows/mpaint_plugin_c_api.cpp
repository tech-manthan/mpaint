#include "include/mpaint/mpaint_plugin_c_api.h"

#include <flutter/plugin_registrar_windows.h>

#include "mpaint_plugin.h"

void MpaintPluginCApiRegisterWithRegistrar(FlutterDesktopPluginRegistrarRef registrar) {
  mpaint::MpaintPlugin::RegisterWithRegistrar(
      flutter::PluginRegistrarManager::GetInstance()->GetRegistrar<flutter::PluginRegistrarWindows>(registrar));
}
