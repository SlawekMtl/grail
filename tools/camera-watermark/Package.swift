// swift-tools-version: 5.9

import PackageDescription

let package = Package(
  name: "GrailCamera",
  platforms: [.macOS("14.0")],
  products: [
    .executable(name: "grail-camera", targets: ["WatermarkHelper"]),
    .executable(name: "grail-camera-extension", targets: ["WatermarkExtension"]),
  ],
  targets: [
    .target(name: "WatermarkKit"),
    .executableTarget(name: "WatermarkHelper", dependencies: ["WatermarkKit"]),
    .executableTarget(name: "WatermarkExtension", dependencies: ["WatermarkKit"]),
    .testTarget(name: "WatermarkKitTests", dependencies: ["WatermarkKit"]),
  ]
)
