// swift-tools-version:6.2
// swift-reference — the Swift reference harness of untype studio.
//
// Compiles the ORIGINAL Swift sources of untype studio, unchanged, and
// exposes them through the `swiftref` command-line executable, so that
// results of the Rust port can be compared with real Swift results.
//
// `Sources/NtakkerCore` and `Sources/UntypeStudioKit` are symbolic links to
// `../untype-studio-s/Sources/…` (the specification, read-only). Nothing is
// copied. Dependencies and pins are those of `../untype-studio-s/Package.swift`
// (and its `Package.resolved`, copied next to this file).
import PackageDescription

let package = Package(
    name: "swift-reference",
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "swiftref", targets: ["swiftref"]),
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
            name: "UntypeStudioKit",
            dependencies: [
                "NtakkerCore",
                .product(name: "Logging", package: "swift-log"),
            ],
            path: "Sources/UntypeStudioKit",
            // `@testable import UntypeStudioKit` in the `kit2b-*` subcommands
            // (the kit's `internal` functions: `forEachChunk`, `cutPoint`,
            // `minutesUserText`, …), also in a release build. The flag makes
            // internal symbols visible; the code compiled is the same.
            swiftSettings: [.unsafeFlags(["-enable-testing"])]
        ),
        // The reference executable: one file per subcommand under
        // `Sources/swiftref/Commands`, registered in `main.swift`.
        .executableTarget(
            name: "swiftref",
            dependencies: [
                "NtakkerCore",
                "UntypeStudioKit",
                .product(name: "Logging", package: "swift-log"),
            ],
            path: "Sources/swiftref"
        ),
    ],
    // Swift 5 language mode, as in untype studio.
    swiftLanguageModes: [.v5]
)
