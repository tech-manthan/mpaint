// Shows an MPaint canvas in a Flutter Texture on Linux. The engine draws each
// frame into memory (mpaint_canvas_attach_pixels); this pixel-buffer texture
// copies the latest frame when Flutter asks for it.

#include "include/mpaint/mpaint_plugin.h"

#include <dlfcn.h>
#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <map>
#include <vector>

namespace {

// The few engine functions the plugin needs, looked up in libmpaint_ffi.so,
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

  bool load() {
    if (attach_pixels) return true;
    void* lib = dlopen("libmpaint_ffi.so", RTLD_NOW | RTLD_NOLOAD);
    if (!lib) lib = dlopen("libmpaint_ffi.so", RTLD_NOW);
    if (!lib) return false;
    attach_pixels = reinterpret_cast<AttachPixels>(dlsym(lib, "mpaint_canvas_attach_pixels"));
    copy_pixels = reinterpret_cast<CopyPixels>(dlsym(lib, "mpaint_canvas_copy_pixels"));
    set_frame_callback = reinterpret_cast<SetFrameCallback>(dlsym(lib, "mpaint_canvas_set_frame_callback"));
    detach = reinterpret_cast<Detach>(dlsym(lib, "mpaint_canvas_detach"));
    return attach_pixels && copy_pixels && set_frame_callback && detach;
  }
};

Engine engine;

}  // namespace

// ---- The texture -----------------------------------------------------------

struct _MpaintTexture {
  FlPixelBufferTexture parent_instance;
  const void* canvas;
  std::vector<uint8_t>* buffer;
};

G_DECLARE_FINAL_TYPE(MpaintTexture, mpaint_texture, MPAINT, TEXTURE, FlPixelBufferTexture)
G_DEFINE_TYPE(MpaintTexture, mpaint_texture, fl_pixel_buffer_texture_get_type())

static gboolean mpaint_texture_copy_pixels(FlPixelBufferTexture* texture, const uint8_t** out, uint32_t* width,
                                           uint32_t* height, GError** error) {
  MpaintTexture* self = MPAINT_TEXTURE(texture);
  for (int attempt = 0; attempt < 2; attempt++) {
    uint32_t w = 0, h = 0;
    engine.copy_pixels(self->canvas, nullptr, 0, &w, &h);
    if (w == 0 || h == 0) break;
    self->buffer->resize(static_cast<size_t>(w) * h * 4);
    // The size can change between the two calls; then try once more.
    if (engine.copy_pixels(self->canvas, self->buffer->data(), self->buffer->size(), &w, &h)) {
      *out = self->buffer->data();
      *width = w;
      *height = h;
      return TRUE;
    }
  }
  g_set_error_literal(error, g_quark_from_static_string("mpaint"), 1, "no frame yet");
  return FALSE;
}

static void mpaint_texture_finalize(GObject* object) {
  delete MPAINT_TEXTURE(object)->buffer;
  G_OBJECT_CLASS(mpaint_texture_parent_class)->finalize(object);
}

static void mpaint_texture_class_init(MpaintTextureClass* klass) {
  FL_PIXEL_BUFFER_TEXTURE_CLASS(klass)->copy_pixels = mpaint_texture_copy_pixels;
  G_OBJECT_CLASS(klass)->finalize = mpaint_texture_finalize;
}

static void mpaint_texture_init(MpaintTexture* self) { self->buffer = new std::vector<uint8_t>(); }

// ---- One view per canvas -----------------------------------------------------

struct View {
  const void* canvas;
  MpaintTexture* texture;
  FlTextureRegistrar* registrar;
  // A frame is waiting to be marked, so frames don't pile up on the main loop.
  std::atomic<bool> pending{false};
  std::atomic<bool> alive{true};
};

// Runs on the main loop.
static gboolean mark_frame(gpointer data) {
  auto* view = static_cast<View*>(data);
  view->pending = false;
  if (view->alive) {
    fl_texture_registrar_mark_texture_frame_available(view->registrar, FL_TEXTURE(view->texture));
  }
  return G_SOURCE_REMOVE;
}

// Runs on the engine's render thread after each frame.
static void on_frame(void* user, uint32_t) {
  auto* view = static_cast<View*>(user);
  bool expected = false;
  if (view->pending.compare_exchange_strong(expected, true)) g_idle_add(mark_frame, view);
}

// ---- The plugin --------------------------------------------------------------

struct _MpaintPlugin {
  GObject parent_instance;
  FlTextureRegistrar* registrar;
  std::map<int64_t, View*>* views;
};

G_DECLARE_FINAL_TYPE(MpaintPlugin, mpaint_plugin, MPAINT, PLUGIN, GObject)
G_DEFINE_TYPE(MpaintPlugin, mpaint_plugin, g_object_get_type())

static void dispose_view(MpaintPlugin* self, int64_t canvas) {
  auto it = self->views->find(canvas);
  if (it == self->views->end()) return;
  View* view = it->second;
  self->views->erase(it);
  view->alive = false;
  engine.set_frame_callback(view->canvas, nullptr, nullptr);
  engine.detach(view->canvas);
  fl_texture_registrar_unregister_texture(self->registrar, FL_TEXTURE(view->texture));
  g_object_unref(view->texture);
  // A mark_frame may still be queued; free the view after it has run.
  g_idle_add(
      [](gpointer data) -> gboolean {
        delete static_cast<View*>(data);
        return G_SOURCE_REMOVE;
      },
      view);
}

static int64_t int_arg(FlValue* args, const char* key, int64_t fallback) {
  FlValue* v = fl_value_lookup_string(args, key);
  return v != nullptr && fl_value_get_type(v) == FL_VALUE_TYPE_INT ? fl_value_get_int(v) : fallback;
}

static void handle_method_call(MpaintPlugin* self, FlMethodCall* call) {
  const gchar* method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlMethodResponse) response = nullptr;
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    response = FL_METHOD_RESPONSE(fl_method_error_response_new("bad_args", "no arguments", nullptr));
  } else if (!engine.load()) {
    response = FL_METHOD_RESPONSE(fl_method_error_response_new("no_engine", "libmpaint_ffi.so not found", nullptr));
  } else {
    int64_t canvas = int_arg(args, "canvas", 0);
    uint32_t width = static_cast<uint32_t>(std::max<int64_t>(1, int_arg(args, "width", 1)));
    uint32_t height = static_cast<uint32_t>(std::max<int64_t>(1, int_arg(args, "height", 1)));
    const void* ptr = reinterpret_cast<const void*>(canvas);
    if (canvas == 0) {
      response = FL_METHOD_RESPONSE(fl_method_error_response_new("bad_args", "no canvas", nullptr));
    } else if (g_strcmp0(method, "createView") == 0 || g_strcmp0(method, "resizeView") == 0) {
      auto it = self->views->find(canvas);
      View* view = it == self->views->end() ? nullptr : it->second;
      if (view == nullptr) {
        view = new View();
        view->canvas = ptr;
        view->registrar = self->registrar;
        view->texture = MPAINT_TEXTURE(g_object_new(mpaint_texture_get_type(), nullptr));
        view->texture->canvas = ptr;
        fl_texture_registrar_register_texture(self->registrar, FL_TEXTURE(view->texture));
        (*self->views)[canvas] = view;
        engine.set_frame_callback(ptr, on_frame, view);
      }
      engine.attach_pixels(ptr, width, height);
      response = FL_METHOD_RESPONSE(
          fl_method_success_response_new(fl_value_new_int(fl_texture_get_id(FL_TEXTURE(view->texture)))));
    } else if (g_strcmp0(method, "disposeView") == 0) {
      dispose_view(self, canvas);
      response = FL_METHOD_RESPONSE(fl_method_success_response_new(nullptr));
    } else {
      response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
    }
  }
  fl_method_call_respond(call, response, nullptr);
}

static void mpaint_plugin_dispose(GObject* object) {
  MpaintPlugin* self = MPAINT_PLUGIN(object);
  if (self->views != nullptr) {
    while (!self->views->empty()) dispose_view(self, self->views->begin()->first);
    delete self->views;
    self->views = nullptr;
  }
  G_OBJECT_CLASS(mpaint_plugin_parent_class)->dispose(object);
}

static void mpaint_plugin_class_init(MpaintPluginClass* klass) { G_OBJECT_CLASS(klass)->dispose = mpaint_plugin_dispose; }

static void mpaint_plugin_init(MpaintPlugin* self) { self->views = new std::map<int64_t, View*>(); }

static void method_call_cb(FlMethodChannel*, FlMethodCall* call, gpointer user_data) {
  handle_method_call(MPAINT_PLUGIN(user_data), call);
}

void mpaint_plugin_register_with_registrar(FlPluginRegistrar* registrar) {
  MpaintPlugin* plugin = MPAINT_PLUGIN(g_object_new(mpaint_plugin_get_type(), nullptr));
  plugin->registrar = fl_plugin_registrar_get_texture_registrar(registrar);
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  g_autoptr(FlMethodChannel) channel =
      fl_method_channel_new(fl_plugin_registrar_get_messenger(registrar), "dev.mpaint/mpaint", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call_cb, g_object_ref(plugin), g_object_unref);
  g_object_unref(plugin);
}
