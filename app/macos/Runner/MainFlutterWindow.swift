import Accelerate
import Cocoa
import CoreVideo
import FlutterMacOS

/// The live picture: the engine hands over pixels, Flutter shows them.
/// Answers "texture" on the channel opentimelapser/preview.
class PreviewTexture: NSObject, FlutterTexture {
  typealias OnPicture = @convention(c) (
    UnsafeMutableRawPointer?, Int, UInt32, UInt32, UnsafePointer<UInt8>?
  ) -> Void
  typealias SetScreen = @convention(c) (OnPicture?, UnsafeMutableRawPointer?, Int64) -> Void

  private let textures: FlutterTextureRegistry
  private let channel: FlutterMethodChannel
  private let lock = NSLock()
  private var now: CVPixelBuffer?
  private var pool: CVPixelBufferPool?
  private var size = (0, 0)
  private var id: Int64 = 0
  private var setScreen: SetScreen?

  init(_ registrar: FlutterPluginRegistrar) {
    textures = registrar.textures
    channel = FlutterMethodChannel(
      name: "opentimelapser/preview", binaryMessenger: registrar.messenger)
    super.init()
    if let engine = dlopen("@rpath/libotl.dylib", RTLD_NOW),
      let found = dlsym(engine, "otl_screen")
    {
      setScreen = unsafeBitCast(found, to: SetScreen.self)
    } else {
      NSLog("No live picture: %s", dlerror().map { String(cString: $0) } ?? "otl_screen is missing")
    }
    // The window lives as long as the app, and stop() comes before it goes.
    setScreen?(
      { user, _, w, h, pixels in
        guard let user, let pixels else { return }
        Unmanaged<PreviewTexture>.fromOpaque(user).takeUnretainedValue()
          .show(pixels, Int(w), Int(h))
      }, Unmanaged.passUnretained(self).toOpaque(), 0)
    channel.setMethodCallHandler { [weak self] call, result in
      if call.method == "texture" {
        result(self?.shown())
      } else {
        result(FlutterMethodNotImplemented)
      }
    }
  }

  /// Flutter takes the texture only once it runs, so it is made when the app first asks for it.
  private func shown() -> Int64? {
    if id == 0 {
      id = textures.register(self)
      if id != 0 { textures.textureFrameAvailable(id) }
    }
    return id == 0 ? nil : id
  }

  /// Returns only when no picture is being handed over.
  func stop() {
    setScreen?(nil, nil, 0)
    setScreen = nil
  }

  /// Called on the engine's own thread.
  private func show(_ pixels: UnsafePointer<UInt8>, _ w: Int, _ h: Int) {
    if pool == nil || size != (w, h) {
      let what: [CFString: Any] = [
        kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
        kCVPixelBufferWidthKey: w,
        kCVPixelBufferHeightKey: h,
        kCVPixelBufferMetalCompatibilityKey: true,
        kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
      ]
      pool = nil
      CVPixelBufferPoolCreate(nil, nil, what as CFDictionary, &pool)
      size = (w, h)
    }
    var made: CVPixelBuffer?
    guard let pool, CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made) == kCVReturnSuccess,
      let made
    else { return }
    CVPixelBufferLockBaseAddress(made, [])
    var from = vImage_Buffer(
      data: UnsafeMutableRawPointer(mutating: pixels), height: vImagePixelCount(h),
      width: vImagePixelCount(w), rowBytes: w * 4)
    var to = vImage_Buffer(
      data: CVPixelBufferGetBaseAddress(made), height: vImagePixelCount(h),
      width: vImagePixelCount(w), rowBytes: CVPixelBufferGetBytesPerRow(made))
    // Red and blue change places.
    vImagePermuteChannels_ARGB8888(&from, &to, [2, 1, 0, 3], vImage_Flags(kvImageNoFlags))
    CVPixelBufferUnlockBaseAddress(made, [])
    lock.lock()
    now = made
    lock.unlock()
    DispatchQueue.main.async {
      if self.id != 0 { self.textures.textureFrameAvailable(self.id) }
    }
  }

  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.lock()
    defer { lock.unlock() }
    return now.map { Unmanaged.passRetained($0) }
  }
}

/// Takes folders and files dropped on the window, and tells the app on the channel
/// opentimelapser/drop: "over" while some are held above the window, "drop" with their paths.
class WindowEvents: NSObject, NSWindowDelegate, NSDraggingDestination {
  private let drop: FlutterMethodChannel
  private var pressed = Date.distantPast

  init(_ messenger: FlutterBinaryMessenger) {
    drop = FlutterMethodChannel(name: "opentimelapser/drop", binaryMessenger: messenger)
    super.init()
  }

  /// The app may ask before it ends, and needs its window for that. A second request ends it
  /// unasked, so a double press counts as one.
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    let last = pressed
    pressed = Date()
    if pressed.timeIntervalSince(last) > 2 { NSApp.terminate(nil) }
    return false
  }

  func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
    drop.invokeMethod("over", arguments: true)
    return .copy
  }

  func draggingExited(_ sender: NSDraggingInfo?) {
    drop.invokeMethod("over", arguments: false)
  }

  func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool {
    return true
  }

  func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
    drop.invokeMethod("over", arguments: false)
    let files =
      sender.draggingPasteboard.readObjects(
        forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    if files.isEmpty { return false }
    drop.invokeMethod("drop", arguments: files.map { $0.path })
    return true
  }
}

class MainFlutterWindow: NSWindow {
  private(set) var preview: PreviewTexture?
  private var events: WindowEvents?

  override func awakeFromNib() {
    let project = FlutterDartProject()
    project.dartEntrypointArguments = Array(CommandLine.arguments.dropFirst())
    let flutterViewController = FlutterViewController(project: project)
    self.contentViewController = flutterViewController
    self.title = "Open Timelapser"
    self.minSize = NSSize(width: 800, height: 560)
    // The first time in the middle, and no larger than the screen. Then as it was left.
    let room = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1480, height: 928)
    let (w, h) = (min(1480, room.width), min(928, room.height))
    self.setFrame(
      NSRect(x: room.midX - w / 2, y: room.midY - h / 2, width: w, height: h), display: true)
    self.setFrameUsingName("Main")
    self.setFrameAutosaveName("Main")

    RegisterGeneratedPlugins(registry: flutterViewController)
    preview = PreviewTexture(flutterViewController.registrar(forPlugin: "PreviewTexture"))
    events = WindowEvents(flutterViewController.engine.binaryMessenger)
    self.delegate = events
    self.registerForDraggedTypes([.fileURL])

    super.awakeFromNib()
  }
}
