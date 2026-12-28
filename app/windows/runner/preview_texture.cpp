#include "preview_texture.h"

#include <dxgi.h>
#include <flutter/standard_method_codec.h>

#include <chrono>
#include <future>

PreviewTexture::PreviewTexture(flutter::PluginRegistrarWindows* registrar)
    : textures_(registrar->texture_registrar()) {
  library_ = ::LoadLibraryW(L"otl.dll");
  if (library_) {
    set_screen_ = reinterpret_cast<SetScreen>(
        ::GetProcAddress(library_, "otl_screen"));
  }

  // The engine must draw on the card the window uses.
  int64_t card = 0;
  if (auto* view = registrar->GetView()) {
    if (IDXGIAdapter* adapter = view->GetGraphicsAdapter()) {
      DXGI_ADAPTER_DESC desc;
      // Without a real card, as in a virtual machine, Windows draws by itself. It
      // is another one each time, so pictures are handed over as pixels then.
      if (SUCCEEDED(adapter->GetDesc(&desc)) &&
          !(desc.VendorId == 0x1414 && desc.DeviceId == 0x8c)) {
        card = (static_cast<int64_t>(desc.AdapterLuid.HighPart) << 32) |
               static_cast<int64_t>(desc.AdapterLuid.LowPart);
      }
      adapter->Release();
    }
  }
  shared_ = card != 0;

  if (shared_) {
    surface_.struct_size = sizeof(surface_);
    surface_.format = kFlutterDesktopPixelFormatBGRA8888;
    texture_ = std::make_unique<flutter::TextureVariant>(
        flutter::GpuSurfaceTexture(
            kFlutterDesktopGpuSurfaceTypeDxgiSharedHandle,
            [this](size_t, size_t) -> const FlutterDesktopGpuSurfaceDescriptor* {
              std::lock_guard<std::mutex> hold(lock_);
              if (!surface_.handle) {
                return nullptr;
              }
              // Read after the lock is let go, while the next picture may
              // already come, so handle and size are kept together here.
              shown_ = surface_;
              return &shown_;
            }));
  } else {
    texture_ =
        std::make_unique<flutter::TextureVariant>(flutter::PixelBufferTexture(
            [this](size_t, size_t) -> const FlutterDesktopPixelBuffer* {
              std::lock_guard<std::mutex> hold(lock_);
              if (incoming_.empty() && showing_.empty()) {
                return nullptr;
              }
              if (!incoming_.empty()) {
                showing_.swap(incoming_);
                incoming_.clear();
                pixels_.width = width_;
                pixels_.height = height_;
                pixels_.buffer = showing_.data();
              }
              return &pixels_;
            }));
  }
  id_ = textures_->RegisterTexture(texture_.get());

  if (set_screen_) {
    set_screen_(&PreviewTexture::Picture, this, card);
  }

  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      registrar->messenger(), "opentimelapser/preview",
      &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler(
      [this](const flutter::MethodCall<flutter::EncodableValue>& call,
             std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>>
                 result) {
        if (call.method_name() == "texture") {
          result->Success(flutter::EncodableValue(id_));
        } else {
          result->NotImplemented();
        }
      });
}

PreviewTexture::~PreviewTexture() {
  // Returns only when no picture is being handed over.
  if (set_screen_) {
    set_screen_(nullptr, nullptr, 0);
  }
  // Flutter lets go of the texture on the thread that draws, which may ask for
  // a picture until then.
  auto gone = std::make_shared<std::promise<void>>();
  textures_->UnregisterTexture(id_, [gone] { gone->set_value(); });
  gone->get_future().wait_for(std::chrono::seconds(1));
}

void PreviewTexture::Picture(void* user, size_t handle, uint32_t w, uint32_t h,
                             const uint8_t* pixels) {
  auto* me = static_cast<PreviewTexture*>(user);
  {
    std::lock_guard<std::mutex> hold(me->lock_);
    if (handle) {
      me->surface_.handle = reinterpret_cast<void*>(handle);
      me->surface_.width = me->surface_.visible_width = w;
      me->surface_.height = me->surface_.visible_height = h;
    } else {
      me->incoming_.assign(pixels, pixels + static_cast<size_t>(w) * h * 4);
      me->width_ = w;
      me->height_ = h;
    }
  }
  me->textures_->MarkTextureFrameAvailable(me->id_);
}
