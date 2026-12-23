# The MPaint Flutter plugin for macOS. The engine is a framework built from
# Rust by tool/build_macos.sh into mpaint/Frameworks/.
Pod::Spec.new do |s|
  s.name             = 'mpaint'
  s.version          = '0.0.1'
  s.summary          = 'GPU painting engine for Flutter (MPaint).'
  s.description      = 'Pressure brushes and tiled layers drawn by the MPaint Rust engine straight into a Flutter texture. MPaint is a separate project from MyPaint.'
  s.homepage         = 'https://github.com/tech-manthan/mpaint'
  s.license          = { :type => 'MIT OR Apache-2.0', :file => '../LICENSE' }
  s.author           = { 'Manthan Sharma' => 'tech-manthan@users.noreply.github.com' }
  s.source           = { :path => '.' }
  s.source_files     = 'mpaint/Sources/mpaint/**/*.swift'
  s.vendored_frameworks = 'mpaint/Frameworks/mpaint_ffi.xcframework'
  s.dependency 'FlutterMacOS'
  s.platform = :osx, '11.0'
  s.frameworks = 'Metal', 'IOSurface', 'CoreVideo', 'AVFoundation', 'CoreMedia', 'ImageIO'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.swift_version = '5.0'
end
