#include "preview_texture.h"

#include <dlfcn.h>

#include <cstdint>
#include <mutex>
#include <vector>

typedef void (*OnPicture)(void* user, size_t handle, uint32_t w, uint32_t h,
                          const uint8_t* pixels);
typedef void (*SetScreen)(OnPicture call, void* user, int64_t card);

struct Pictures {
  std::mutex lock;
  std::vector<uint8_t> incoming, showing;
  uint32_t incoming_w = 0, incoming_h = 0, w = 0, h = 0;
};
static Pictures pictures;

G_DECLARE_FINAL_TYPE(PreviewTexture, preview_texture, PREVIEW, TEXTURE,
                     FlPixelBufferTexture)
struct _PreviewTexture {
  FlPixelBufferTexture parent_instance;
};
G_DEFINE_TYPE(PreviewTexture, preview_texture, fl_pixel_buffer_texture_get_type())

static gboolean copy_pixels(FlPixelBufferTexture* texture, const uint8_t** out,
                            uint32_t* width, uint32_t* height, GError** error) {
  std::lock_guard<std::mutex> hold(pictures.lock);
  if (!pictures.incoming.empty()) {
    pictures.showing.swap(pictures.incoming);
    pictures.incoming.clear();
    pictures.w = pictures.incoming_w;
    pictures.h = pictures.incoming_h;
  }
  if (pictures.showing.empty()) {
    // Before the first picture.
    static const uint8_t dark[4] = {0, 0, 0, 255};
    *out = dark;
    *width = *height = 1;
    return TRUE;
  }
  *out = pictures.showing.data();
  *width = pictures.w;
  *height = pictures.h;
  return TRUE;
}

static void preview_texture_class_init(PreviewTextureClass* klass) {
  FL_PIXEL_BUFFER_TEXTURE_CLASS(klass)->copy_pixels = copy_pixels;
}
static void preview_texture_init(PreviewTexture* self) {}

static FlTextureRegistrar* registrar = nullptr;
static FlTexture* texture = nullptr;
static FlMethodChannel* channel = nullptr;
static SetScreen set_screen = nullptr;

// Called on the engine's own thread.
static void on_picture(void* user, size_t handle, uint32_t w, uint32_t h,
                       const uint8_t* pixels) {
  if (!pixels) {
    return;
  }
  {
    std::lock_guard<std::mutex> hold(pictures.lock);
    pictures.incoming.assign(pixels, pixels + static_cast<size_t>(w) * h * 4);
    pictures.incoming_w = w;
    pictures.incoming_h = h;
  }
  fl_texture_registrar_mark_texture_frame_available(registrar, texture);
}

static void on_call(FlMethodChannel* channel, FlMethodCall* call,
                    gpointer user_data) {
  g_autoptr(FlMethodResponse) response = nullptr;
  if (g_strcmp0(fl_method_call_get_name(call), "texture") == 0) {
    g_autoptr(FlValue) id = fl_value_new_int(fl_texture_get_id(texture));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(id));
  } else {
    response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  }
  fl_method_call_respond(call, response, nullptr);
}

void preview_start(FlView* view) {
  g_autoptr(FlPluginRegistrar) plugin = fl_plugin_registry_get_registrar_for_plugin(
      FL_PLUGIN_REGISTRY(view), "PreviewTexture");
  registrar = FL_TEXTURE_REGISTRAR(
      g_object_ref(fl_plugin_registrar_get_texture_registrar(plugin)));
  texture = FL_TEXTURE(g_object_new(preview_texture_get_type(), nullptr));
  fl_texture_registrar_register_texture(registrar, texture);

  if (void* engine = dlopen("libotl.so", RTLD_NOW)) {
    set_screen = reinterpret_cast<SetScreen>(dlsym(engine, "otl_screen"));
  } else {
    g_warning("%s", dlerror());
  }
  if (set_screen) {
    set_screen(on_picture, nullptr, 0);
  }

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel = fl_method_channel_new(fl_plugin_registrar_get_messenger(plugin),
                                  "opentimelapser/preview",
                                  FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, on_call, nullptr, nullptr);
}

void preview_stop() {
  if (set_screen) {
    set_screen(nullptr, nullptr, 0);
    set_screen = nullptr;
  }
}
