#include "mpaint_plugin.h"

// clang-format off
#include <windows.h>
// clang-format on

#include <flutter/standard_method_codec.h>

#include <algorithm>
#include <functional>
#include <mutex>
#include <string>
#include <vector>

namespace mpaint {

namespace {

// The few engine functions the plugin needs, looked up in mpaint_ffi.dll,
// which the Dart side loads too.
using AttachPixels = bool (*)(const void*, uint32_t, uint32_t);
using CopyPixels = bool (*)(const void*, uint8_t*, size_t, uint32_t*, uint32_t*);
using FrameCallback = void (*)(void*, uint32_t);
using SetFrameCallback = void (*)(const void*, FrameCallback, void*);
using Detach = void (*)(const void*);

struct Engine {
  AttachPixels attach_pixels = nullptr;
  CopyPixels copy_pixels = nullptr;
  SetFrameCallback set_frame_callback = nullptr;
  Detach detach = nullptr;

  bool Load() {
    if (attach_pixels) return true;
    HMODULE lib = GetModuleHandleW(L"mpaint_ffi.dll");
    if (!lib) lib = LoadLibraryW(L"mpaint_ffi.dll");
    if (!lib) return false;
    attach_pixels = reinterpret_cast<AttachPixels>(GetProcAddress(lib, "mpaint_canvas_attach_pixels"));
    copy_pixels = reinterpret_cast<CopyPixels>(GetProcAddress(lib, "mpaint_canvas_copy_pixels"));
    set_frame_callback = reinterpret_cast<SetFrameCallback>(GetProcAddress(lib, "mpaint_canvas_set_frame_callback"));
    detach = reinterpret_cast<Detach>(GetProcAddress(lib, "mpaint_canvas_detach"));
    return attach_pixels && copy_pixels && set_frame_callback && detach;
  }
};

Engine engine;

int64_t IntArg(const flutter::EncodableMap& args, const char* key, int64_t fallback) {
  auto it = args.find(flutter::EncodableValue(key));
  if (it == args.end()) return fallback;
  if (const auto* v = std::get_if<int32_t>(&it->second)) return *v;
  if (const auto* v = std::get_if<int64_t>(&it->second)) return *v;
  return fallback;
}

}  // namespace

// One canvas shown in one texture.
class View {
 public:
  View(const void* canvas, flutter::TextureRegistrar* textures) : canvas_(canvas), textures_(textures) {
    texture_ = std::make_unique<flutter::TextureVariant>(
        flutter::PixelBufferTexture([this](size_t, size_t) -> const FlutterDesktopPixelBuffer* { return Copy(); }));
    id_ = textures_->RegisterTexture(texture_.get());
  }

  int64_t id() const { return id_; }

  // The engine's render thread calls this after each frame.
  static void OnFrame(void* user, uint32_t) {
    auto* view = static_cast<View*>(user);
    view->textures_->MarkTextureFrameAvailable(view->id_);
  }

  // Unregisters the texture; `done` runs once Flutter no longer uses it.
  void Unregister(std::function<void()> done) { textures_->UnregisterTexture(id_, std::move(done)); }

 private:
  // Flutter's raster thread asks for the latest frame.
  const FlutterDesktopPixelBuffer* Copy() {
    std::lock_guard<std::mutex> lock(mutex_);
    for (int attempt = 0; attempt < 2; attempt++) {
      uint32_t w = 0, h = 0;
      engine.copy_pixels(canvas_, nullptr, 0, &w, &h);
      if (w == 0 || h == 0) return nullptr;
      buffer_.resize(static_cast<size_t>(w) * h * 4);
      if (engine.copy_pixels(canvas_, buffer_.data(), buffer_.size(), &w, &h)) {
        pixels_.buffer = buffer_.data();
        pixels_.width = w;
        pixels_.height = h;
        return &pixels_;
      }
    }
    return nullptr;
  }

  const void* canvas_;
  flutter::TextureRegistrar* textures_;
  std::unique_ptr<flutter::TextureVariant> texture_;
  int64_t id_ = -1;
  std::mutex mutex_;
  std::vector<uint8_t> buffer_;
  FlutterDesktopPixelBuffer pixels_{};
};

void MpaintPlugin::RegisterWithRegistrar(flutter::PluginRegistrarWindows* registrar) {
  auto channel = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      registrar->messenger(), "dev.mpaint/mpaint", &flutter::StandardMethodCodec::GetInstance());
  auto plugin = std::make_unique<MpaintPlugin>(registrar->texture_registrar());
  channel->SetMethodCallHandler([p = plugin.get()](const auto& call, auto result) {
    p->HandleMethodCall(call, std::move(result));
  });
  registrar->AddPlugin(std::move(plugin));
}

MpaintPlugin::MpaintPlugin(flutter::TextureRegistrar* textures) : textures_(textures) {}

MpaintPlugin::~MpaintPlugin() {
  while (!views_.empty()) Dispose(views_.begin()->first);
}

void MpaintPlugin::Dispose(int64_t canvas) {
  auto it = views_.find(canvas);
  if (it == views_.end()) return;
  std::shared_ptr<View> view = it->second;
  views_.erase(it);
  const void* ptr = reinterpret_cast<const void*>(canvas);
  engine.set_frame_callback(ptr, nullptr, nullptr);
  engine.detach(ptr);
  // Keep the view alive until Flutter has let go of its texture.
  view->Unregister([view]() {});
}

void MpaintPlugin::HandleMethodCall(const flutter::MethodCall<flutter::EncodableValue>& call,
                                    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
  if (!args) {
    result->Error("bad_args", "no arguments");
    return;
  }
  if (!engine.Load()) {
    result->Error("no_engine", "mpaint_ffi.dll not found");
    return;
  }
  int64_t canvas = IntArg(*args, "canvas", 0);
  if (canvas == 0) {
    result->Error("bad_args", "no canvas");
    return;
  }
  const void* ptr = reinterpret_cast<const void*>(canvas);
  const std::string& method = call.method_name();
  if (method == "createView" || method == "resizeView") {
    auto width = static_cast<uint32_t>(std::max<int64_t>(1, IntArg(*args, "width", 1)));
    auto height = static_cast<uint32_t>(std::max<int64_t>(1, IntArg(*args, "height", 1)));
    auto it = views_.find(canvas);
    std::shared_ptr<View> view;
    if (it == views_.end()) {
      view = std::make_shared<View>(ptr, textures_);
      views_[canvas] = view;
      engine.set_frame_callback(ptr, &View::OnFrame, view.get());
    } else {
      view = it->second;
    }
    engine.attach_pixels(ptr, width, height);
    result->Success(flutter::EncodableValue(view->id()));
  } else if (method == "disposeView") {
    Dispose(canvas);
    result->Success();
  } else {
    result->NotImplemented();
  }
}

}  // namespace mpaint
