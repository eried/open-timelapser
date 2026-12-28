#ifndef RUNNER_PREVIEW_TEXTURE_H_
#define RUNNER_PREVIEW_TEXTURE_H_

#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <flutter/plugin_registrar_windows.h>
#include <windows.h>

#include <cstdint>
#include <memory>
#include <mutex>
#include <vector>

// Shows the engine's pictures as a Flutter texture. The engine draws on the
// graphics card and passes a handle, so nothing is copied through main memory.
class PreviewTexture {
 public:
  explicit PreviewTexture(flutter::PluginRegistrarWindows* registrar);
  ~PreviewTexture();

  PreviewTexture(const PreviewTexture&) = delete;
  PreviewTexture& operator=(const PreviewTexture&) = delete;

 private:
  using OnPicture = void (*)(void* user, size_t handle, uint32_t w, uint32_t h,
                             const uint8_t* pixels);
  using SetScreen = void (*)(OnPicture call, void* user, int64_t card);

  static void Picture(void* user, size_t handle, uint32_t w, uint32_t h,
                      const uint8_t* pixels);

  flutter::TextureRegistrar* textures_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
  HMODULE library_ = nullptr;
  SetScreen set_screen_ = nullptr;

  std::mutex lock_;
  bool shared_ = false;
  std::unique_ptr<flutter::TextureVariant> texture_;
  int64_t id_ = -1;
  // The newest picture, and the one Flutter was given last.
  FlutterDesktopGpuSurfaceDescriptor surface_ = {};
  FlutterDesktopGpuSurfaceDescriptor shown_ = {};
  // Used only when the handle can't be shared.
  std::vector<uint8_t> incoming_;
  std::vector<uint8_t> showing_;
  size_t width_ = 0;
  size_t height_ = 0;
  FlutterDesktopPixelBuffer pixels_ = {};
};

#endif  // RUNNER_PREVIEW_TEXTURE_H_
