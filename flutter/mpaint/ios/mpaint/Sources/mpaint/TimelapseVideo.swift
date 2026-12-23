import AVFoundation
import CoreGraphics
import CoreVideo
import ImageIO

/// Turns timelapse frames (JPEG files, oldest first) into an H.264 MP4 with
/// the system's own encoder. Frames are timed evenly at `fps`; the last one
/// is held for `holdLast` more frames.
enum TimelapseVideo {
  private static func load(_ path: String) -> CGImage? {
    guard let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil) else { return nil }
    return CGImageSourceCreateImageAtIndex(src, 0, nil)
  }

  static func encode(frames: [String], output: String, fps: Int, holdLast: Int) -> Bool {
    guard let firstPath = frames.first, let lastPath = frames.last, let first = load(firstPath) else { return false }
    let rate = Int32(min(max(fps, 1), 60))
    // Encoders want even sizes.
    let width = first.width & ~1
    let height = first.height & ~1
    guard width >= 16, height >= 16 else { return false }
    let url = URL(fileURLWithPath: output)
    try? FileManager.default.removeItem(at: url)
    guard let writer = try? AVAssetWriter(outputURL: url, fileType: .mp4) else { return false }
    let input = AVAssetWriterInput(
      mediaType: .video,
      outputSettings: [
        AVVideoCodecKey: AVVideoCodecType.h264,
        AVVideoWidthKey: width,
        AVVideoHeightKey: height,
      ])
    input.expectsMediaDataInRealTime = false
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(
      assetWriterInput: input,
      sourcePixelBufferAttributes: [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferWidthKey as String: width,
        kCVPixelBufferHeightKey as String: height,
      ])
    guard writer.canAdd(input) else { return false }
    writer.add(input)
    guard writer.startWriting() else { return false }
    writer.startSession(atSourceTime: .zero)

    let list = frames + Array(repeating: lastPath, count: min(max(holdLast, 0), 600))
    var index: Int64 = 0
    var image: CGImage? = first
    var imagePath = firstPath
    var failed = false
    for path in list {
      autoreleasepool {
        if path != imagePath {
          image = load(path)
          imagePath = path
        }
        guard let img = image, let pool = adaptor.pixelBufferPool else { return }
        var buffer: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer) == kCVReturnSuccess, let pb = buffer else {
          return
        }
        CVPixelBufferLockBaseAddress(pb, [])
        if let ctx = CGContext(
          data: CVPixelBufferGetBaseAddress(pb), width: width, height: height, bitsPerComponent: 8,
          bytesPerRow: CVPixelBufferGetBytesPerRow(pb), space: CGColorSpaceCreateDeviceRGB(),
          bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        {
          ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
          ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
          ctx.interpolationQuality = .high
          ctx.draw(img, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        CVPixelBufferUnlockBaseAddress(pb, [])
        var waited = 0
        while !input.isReadyForMoreMediaData && waited < 2000 {
          Thread.sleep(forTimeInterval: 0.005)
          waited += 1
        }
        if !adaptor.append(pb, withPresentationTime: CMTime(value: index, timescale: rate)) {
          failed = true
        }
        index += 1
      }
      if failed { break }
    }
    input.markAsFinished()
    let done = DispatchSemaphore(value: 0)
    writer.finishWriting { done.signal() }
    done.wait()
    let ok = !failed && index > 0 && writer.status == .completed
    if !ok { try? FileManager.default.removeItem(at: url) }
    return ok
  }
}
