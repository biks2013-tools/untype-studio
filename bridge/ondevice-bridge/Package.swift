// swift-tools-version:6.2
// ondevice-bridge — the Swift side of untype studio 2's on-device
// transcription providers (WhisperKit, Parakeet).
//
// Produces the dynamic library `libUntypeOnDevice.dylib`: a C ABI
// (`include/untype_ondevice.h`) over the ORIGINAL Swift provider classes
// of untype studio. `Sources/NtakkerCore` is a symbolic link to
// `../untype-studio/Sources/NtakkerCore` (the specification, read-only);
// nothing is copied. Dependencies and pins are those of
// `../untype-studio/Package.swift` (and its `Package.resolved`, copied
// next to this file).
import PackageDescription

let package = Package(
    name: "ondevice-bridge",
    platforms: [.macOS(.v26)],
    products: [
        .library(name: "UntypeOnDevice", type: .dynamic, targets: ["UntypeOnDevice"]),
        // Calls the original providers directly (no C ABI), for the
        // differential test of crates/ondevice-bridge.
        .executable(name: "ondevice-reference", targets: ["ondevice-reference"]),
    ],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.5.0"),
        .package(url: "https://github.com/apple/swift-log", from: "1.5.4"),
        // WhisperKit (on-device Whisper). Same pin as untype studio.
        .package(url: "https://github.com/argmaxinc/argmax-oss-swift.git", exact: "0.18.0"),
        // Parakeet TDT V3 (on-device). Same pin as untype studio.
        .package(url: "https://github.com/FluidInference/FluidAudio", exact: "0.8.2"),
    ],
    targets: [
        .target(
            name: "NtakkerCore",
            dependencies: [
                .product(name: "Logging", package: "swift-log"),
                .product(name: "ArgumentParser", package: "swift-argument-parser"),
                .product(name: "WhisperKit", package: "argmax-oss-swift"),
                .product(name: "FluidAudio", package: "FluidAudio"),
            ],
            path: "Sources/NtakkerCore"
        ),
        .target(
            name: "UntypeOnDevice",
            dependencies: [
                "NtakkerCore",
                .product(name: "Logging", package: "swift-log"),
            ],
            path: "Sources/UntypeOnDevice"
        ),
        .executableTarget(
            name: "ondevice-reference",
            dependencies: [
                "NtakkerCore",
                .product(name: "Logging", package: "swift-log"),
            ],
            path: "Sources/ondevice-reference"
        ),
    ],
    // Swift 5 language mode, as in untype studio.
    swiftLanguageModes: [.v5]
)
