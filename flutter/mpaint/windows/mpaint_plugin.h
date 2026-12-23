#ifndef FLUTTER_PLUGIN_MPAINT_PLUGIN_H_
#define FLUTTER_PLUGIN_MPAINT_PLUGIN_H_

#include <flutter/method_channel.h>
#include <flutter/plugin_registrar_windows.h>
#include <flutter/texture_registrar.h>

#include <cstdint>
#include <map>
#include <memory>

namespace mpaint {

class View;

// Shows MPaint canvases in Flutter textures on Windows. The engine draws each
// frame into memory; a pixel-buffer texture copies the latest one.
class MpaintPlugin : public flutter::Plugin {
 public:
  static void RegisterWithRegistrar(flutter::PluginRegistrarWindows* registrar);

  explicit MpaintPlugin(flutter::TextureRegistrar* textures);
  ~MpaintPlugin() override;

  MpaintPlugin(const MpaintPlugin&) = delete;
  MpaintPlugin& operator=(const MpaintPlugin&) = delete;

  void HandleMethodCall(const flutter::MethodCall<flutter::EncodableValue>& call,
                        std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

 private:
  void Dispose(int64_t canvas);

  flutter::TextureRegistrar* textures_;
  std::map<int64_t, std::shared_ptr<View>> views_;
};

}  // namespace mpaint

#endif  // FLUTTER_PLUGIN_MPAINT_PLUGIN_H_
