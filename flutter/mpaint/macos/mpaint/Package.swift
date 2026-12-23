// swift-tools-version: 5.9
// The MPaint Flutter plugin for macOS (Swift Package Manager). The engine is a
// framework built from Rust by tool/build_macos.sh into Frameworks/.

import PackageDescription

let package = Package(
    name: "mpaint",
    platforms: [
        .macOS("11.0")
    ],
    products: [
        .library(name: "mpaint", targets: ["mpaint"])
    ],
    dependencies: [
        .package(name: "FlutterFramework", path: "../FlutterFramework")
    ],
    targets: [
        .binaryTarget(name: "mpaint_ffi", path: "Frameworks/mpaint_ffi.xcframework"),
        .target(
            name: "mpaint",
            dependencies: [
                .product(name: "FlutterFramework", package: "FlutterFramework"),
                "mpaint_ffi",
            ],
            resources: []
        ),
    ]
)
