import AVFoundation

/// A sound for an animation: playing it with the system's own player, its
/// length and loudness outline for a timeline, and putting it under a
/// video. No codec ships with the app.
enum Sound {
  private static var player: AVAudioPlayer?

  static func play(path: String, startMs: Int) -> Bool {
    stop()
    guard let p = try? AVAudioPlayer(contentsOf: URL(fileURLWithPath: path)) else { return false }
    p.currentTime = Double(max(startMs, 0)) / 1000
    p.prepareToPlay()
    player = p
    return p.play()
  }

  static func stop() {
    player?.stop()
    player = nil
  }

  /// Length in milliseconds and `buckets` loudness peaks from 0 to 1.
  static func info(path: String, buckets: Int) -> [String: Any]? {
    guard let file = try? AVAudioFile(forReading: URL(fileURLWithPath: path)) else { return nil }
    let format = file.processingFormat
    let frames = file.length
    guard frames > 0, format.sampleRate > 0 else { return nil }
    let n = min(max(buckets, 1), 4000)
    var peaks = [Float](repeating: 0, count: n)
    let chunk: AVAudioFrameCount = 65536
    guard let buf = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: chunk) else { return nil }
    var pos: AVAudioFramePosition = 0
    while pos < frames {
      do {
        try file.read(into: buf, frameCount: chunk)
      } catch {
        break
      }
      let got = Int(buf.frameLength)
      if got == 0 { break }
      if let data = buf.floatChannelData {
        for ch in 0..<Int(format.channelCount) {
          let p = data[ch]
          for i in 0..<got {
            let b = min(Int((pos + AVAudioFramePosition(i)) * AVAudioFramePosition(n) / frames), n - 1)
            let v = abs(p[i])
            if v > peaks[b] { peaks[b] = v }
          }
        }
      }
      pos += AVAudioFramePosition(got)
    }
    let ms = Int(Double(frames) / format.sampleRate * 1000)
    return ["durationMs": ms, "peaks": peaks.map { Double(min($0, 1)) }]
  }

  /// Puts the sound, from `startMs`, under the video at `video`, cut to the
  /// video's length. The video's file is replaced. Returns whether it worked.
  static func addAudio(video: String, audio: String, startMs: Int) -> Bool {
    let videoURL = URL(fileURLWithPath: video)
    let videoAsset = AVURLAsset(url: videoURL)
    let audioAsset = AVURLAsset(url: URL(fileURLWithPath: audio))
    guard let videoTrack = videoAsset.tracks(withMediaType: .video).first,
      let audioTrack = audioAsset.tracks(withMediaType: .audio).first
    else { return false }
    let comp = AVMutableComposition()
    guard
      let v = comp.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid),
      let a = comp.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
    else { return false }
    let duration = videoAsset.duration
    do {
      try v.insertTimeRange(CMTimeRange(start: .zero, duration: duration), of: videoTrack, at: .zero)
      let start = CMTime(value: CMTimeValue(max(startMs, 0)), timescale: 1000)
      let left = CMTimeSubtract(audioAsset.duration, start)
      let length = CMTimeMinimum(duration, left)
      if CMTimeCompare(length, .zero) > 0 {
        try a.insertTimeRange(CMTimeRange(start: start, duration: length), of: audioTrack, at: .zero)
      }
    } catch {
      return false
    }
    let tmp = videoURL.deletingLastPathComponent().appendingPathComponent(".sound-" + videoURL.lastPathComponent)
    try? FileManager.default.removeItem(at: tmp)
    guard let export = AVAssetExportSession(asset: comp, presetName: AVAssetExportPresetHighestQuality) else {
      return false
    }
    export.outputURL = tmp
    export.outputFileType = .mp4
    let done = DispatchSemaphore(value: 0)
    export.exportAsynchronously { done.signal() }
    done.wait()
    guard export.status == .completed else {
      try? FileManager.default.removeItem(at: tmp)
      return false
    }
    do {
      _ = try FileManager.default.replaceItemAt(videoURL, withItemAt: tmp)
    } catch {
      return false
    }
    return true
  }
}
