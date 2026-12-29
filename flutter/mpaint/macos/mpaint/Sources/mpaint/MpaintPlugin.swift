import CoreVideo
import FlutterMacOS
import Foundation
import IOSurface

// The engine's C functions, found at run time in mpaint_ffi.framework, so the
// plugin needs no module map or bridging header.
private typealias AttachFn = @convention(c) (UnsafeRawPointer?, UnsafePointer<UnsafeMutableRawPointer?>?, UInt32, UInt32, UInt32) -> Bool
private typealias FrameCallback = @convention(c) (UnsafeMutableRawPointer?, UInt32) -> Void
private typealias SetCallbackFn = @convention(c) (UnsafeRawPointer?, FrameCallback?, UnsafeMutableRawPointer?) -> Void
private typealias DetachFn = @convention(c) (UnsafeRawPointer?) -> Void

private enum Native {
  static let handle: UnsafeMutableRawPointer? = {
    if let dir = Bundle.main.privateFrameworksPath,
      let h = dlopen(dir + "/mpaint_ffi.framework/mpaint_ffi", RTLD_NOW)
    {
      return h
    }
    if let h = dlopen("mpaint_ffi.framework/mpaint_ffi", RTLD_NOW) { return h }
    return dlopen(nil, RTLD_NOW)
  }()

  static func fn<T>(_ name: String, _: T.Type) -> T? {
    guard let h = handle, let sym = dlsym(h, name) else { return nil }
    return unsafeBitCast(sym, to: T.self)
  }

  static let attach = fn("mpaint_canvas_attach_iosurfaces", AttachFn.self)
  static let setCallback = fn("mpaint_canvas_set_frame_callback", SetCallbackFn.self)
  static let detach = fn("mpaint_canvas_detach", DetachFn.self)
}

/// A ring of IOSurface-backed pixel buffers. The engine draws into them with
/// Metal; Flutter reads the newest finished one. No copy per frame.
final class MpaintTexture: NSObject, FlutterTexture {
  let canvas: UnsafeRawPointer
  private(set) var buffers: [CVPixelBuffer] = []
  private let lock = NSLock()
  private var current = 0
  var textureId: Int64 = 0
  weak var registry: FlutterTextureRegistry?

  init?(canvas: UnsafeRawPointer, width: Int, height: Int, count: Int = 3) {
    self.canvas = canvas
    super.init()
    let attrs: [String: Any] = [
      kCVPixelBufferIOSurfacePropertiesKey as String: [:] as [String: Any],
      kCVPixelBufferMetalCompatibilityKey as String: true,
    ]
    for _ in 0..<count {
      var pb: CVPixelBuffer?
      let status = CVPixelBufferCreate(
        kCFAllocatorDefault, width, height, kCVPixelFormatType_32BGRA, attrs as CFDictionary, &pb)
      guard status == kCVReturnSuccess, let buffer = pb else { return nil }
      buffers.append(buffer)
    }
  }

  func attach() -> Bool {
    guard let attach = Native.attach, let setCallback = Native.setCallback else { return false }
    let surfaces: [UnsafeMutableRawPointer?] = buffers.map { pb in
      guard let s = CVPixelBufferGetIOSurface(pb)?.takeUnretainedValue() else { return nil }
      return Unmanaged.passUnretained(s).toOpaque()
    }
    if surfaces.contains(where: { $0 == nil }) { return false }
    let me = Unmanaged.passUnretained(self).toOpaque()
    setCallback(canvas, { user, index in
      guard let user = user else { return }
      let tex = Unmanaged<MpaintTexture>.fromOpaque(user).takeUnretainedValue()
      tex.frameDone(Int(index))
    }, me)
    let width = UInt32(CVPixelBufferGetWidth(buffers[0]))
    let height = UInt32(CVPixelBufferGetHeight(buffers[0]))
    return surfaces.withUnsafeBufferPointer { ptr in
      attach(canvas, ptr.baseAddress, UInt32(surfaces.count), width, height)
    }
  }

  /// Called on the engine's render thread when buffer `index` is complete.
  func frameDone(_ index: Int) {
    lock.lock()
    current = index
    lock.unlock()
    registry?.textureFrameAvailable(textureId)
  }

  func detach() {
    Native.setCallback?(canvas, nil, nil)
    Native.detach?(canvas)
  }

  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.lock()
    defer { lock.unlock() }
    guard current < buffers.count else { return nil }
    return Unmanaged.passRetained(buffers[current])
  }
}

public class MpaintPlugin: NSObject, FlutterPlugin {
  private let registry: FlutterTextureRegistry
  private var views: [Int: MpaintTexture] = [:]

  init(registry: FlutterTextureRegistry) {
    self.registry = registry
  }

  public static func register(with registrar: FlutterPluginRegistrar) {
    let channel = FlutterMethodChannel(name: "dev.mpaint/mpaint", binaryMessenger: registrar.messenger)
    let instance = MpaintPlugin(registry: registrar.textures)
    registrar.addMethodCallDelegate(instance, channel: channel)
  }

  private func dispose(_ canvas: Int) {
    if let old = views.removeValue(forKey: canvas) {
      old.detach()
      registry.unregisterTexture(old.textureId)
    }
  }

  public func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "playSound":
      guard let path = args["path"] as? String else {
        result(FlutterError(code: "bad_args", message: "no path", details: nil))
        return
      }
      result(Sound.play(path: path, startMs: (args["startMs"] as? NSNumber)?.intValue ?? 0))
      return
    case "stopSound":
      Sound.stop()
      result(true)
      return
    case "soundInfo":
      guard let path = args["path"] as? String else {
        result(FlutterError(code: "bad_args", message: "no path", details: nil))
        return
      }
      let buckets = (args["buckets"] as? NSNumber)?.intValue ?? 400
      DispatchQueue.global(qos: .userInitiated).async {
        let info = Sound.info(path: path, buckets: buckets)
        DispatchQueue.main.async { result(info) }
      }
      return
    default:
      break
    }
    if call.method == "encodeTimelapse" {
      let frames = args["frames"] as? [String] ?? []
      guard let output = args["output"] as? String else {
        result(FlutterError(code: "bad_args", message: "no output", details: nil))
        return
      }
      let fps = (args["fps"] as? NSNumber)?.intValue ?? 30
      let hold = (args["holdLast"] as? NSNumber)?.intValue ?? 0
      let audio = args["audio"] as? String
      let audioStart = (args["audioStartMs"] as? NSNumber)?.intValue ?? 0
      // Encoding takes a while; keep it off the main thread.
      DispatchQueue.global(qos: .userInitiated).async {
        var ok = TimelapseVideo.encode(frames: frames, output: output, fps: fps, holdLast: hold)
        // Without its sound the video is still kept.
        if ok, let audio = audio {
          ok = Sound.addAudio(video: output, audio: audio, startMs: audioStart) || ok
        }
        DispatchQueue.main.async { result(ok) }
      }
      return
    }
    guard let canvas = (args["canvas"] as? NSNumber)?.intValue, canvas != 0,
      let pointer = UnsafeRawPointer(bitPattern: canvas)
    else {
      result(FlutterError(code: "bad_args", message: "no canvas", details: nil))
      return
    }
    switch call.method {
    case "createView", "resizeView":
      let width = max(1, (args["width"] as? NSNumber)?.intValue ?? 1)
      let height = max(1, (args["height"] as? NSNumber)?.intValue ?? 1)
      let oldId = views[canvas]?.textureId
      if let old = views.removeValue(forKey: canvas) { old.detach() }
      guard let tex = MpaintTexture(canvas: pointer, width: width, height: height) else {
        result(FlutterError(code: "no_buffer", message: "could not create pixel buffers", details: nil))
        return
      }
      tex.registry = registry
      if let oldId = oldId { registry.unregisterTexture(oldId) }
      tex.textureId = registry.register(tex)
      guard tex.attach() else {
        registry.unregisterTexture(tex.textureId)
        result(FlutterError(code: "attach_failed", message: "the engine could not use the IOSurfaces", details: nil))
        return
      }
      views[canvas] = tex
      // A resize gives a new texture id; the Dart side keeps the first one,
      // so tell it.
      result(Int(tex.textureId))
    case "disposeView":
      dispose(canvas)
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}
