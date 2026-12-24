#include "drop_target.h"

#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <flutter/standard_method_codec.h>
#include <shellapi.h>
#include <wrl/implements.h>

#include <memory>
#include <string>

#include "utils.h"

namespace {

using flutter::EncodableList;
using flutter::EncodableValue;
using Microsoft::WRL::ClassicCom;
using Microsoft::WRL::RuntimeClass;
using Microsoft::WRL::RuntimeClassFlags;

FORMATETC kFiles = {CF_HDROP, nullptr, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};

// What Windows talks to while something is dragged. It keeps this until the
// window lets go of it.
class Dropped
    : public RuntimeClass<RuntimeClassFlags<ClassicCom>, IDropTarget> {
 public:
  explicit Dropped(flutter::BinaryMessenger* messenger)
      : channel_(messenger, "opentimelapser/drop",
                 &flutter::StandardMethodCodec::GetInstance()) {}

  IFACEMETHODIMP DragEnter(IDataObject* what, DWORD keys, POINTL at,
                           DWORD* effect) override {
    files_ = (*effect & (DROPEFFECT_COPY | DROPEFFECT_LINK)) &&
             what->QueryGetData(&kFiles) == S_OK;
    if (files_) {
      Tell("over", EncodableValue(true));
    }
    return DragOver(keys, at, effect);
  }

  IFACEMETHODIMP DragOver(DWORD, POINTL, DWORD* effect) override {
    // Never moved, or they would be gone from where they are. A whole drive can
    // only be linked.
    const DWORD wanted = *effect & DROPEFFECT_COPY ? DROPEFFECT_COPY
                                                   : *effect & DROPEFFECT_LINK;
    *effect = files_ ? wanted : DROPEFFECT_NONE;
    return S_OK;
  }

  IFACEMETHODIMP DragLeave() override {
    if (files_) {
      Tell("over", EncodableValue(false));
    }
    return S_OK;
  }

  IFACEMETHODIMP Drop(IDataObject* what, DWORD keys, POINTL at,
                      DWORD* effect) override {
    DragLeave();
    STGMEDIUM medium = {};
    if (files_ && SUCCEEDED(what->GetData(&kFiles, &medium))) {
      EncodableList paths;
      HDROP files = static_cast<HDROP>(medium.hGlobal);
      const UINT count = ::DragQueryFileW(files, 0xFFFFFFFF, nullptr, 0);
      for (UINT i = 0; i < count; i++) {
        std::wstring path(::DragQueryFileW(files, i, nullptr, 0), L'\0');
        ::DragQueryFileW(files, i, path.data(),
                         static_cast<UINT>(path.size()) + 1);
        paths.push_back(EncodableValue(Utf8FromUtf16(path.c_str())));
      }
      ::ReleaseStgMedium(&medium);
      Tell("drop", EncodableValue(paths));
    }
    return DragOver(keys, at, effect);
  }

 private:
  void Tell(const char* name, EncodableValue what) {
    channel_.InvokeMethod(name, std::make_unique<EncodableValue>(what));
  }

  flutter::MethodChannel<EncodableValue> channel_;

  // Whether files are being held, and not a text or a picture from a website.
  bool files_ = false;
};

}  // namespace

DropTarget::DropTarget(HWND window, flutter::BinaryMessenger* messenger)
    : window_(window) {
  ::RegisterDragDrop(window_,
                     Microsoft::WRL::Make<Dropped>(messenger).Get());
}

DropTarget::~DropTarget() {
  ::RevokeDragDrop(window_);
}
