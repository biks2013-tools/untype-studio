// swift-tools-version:6.2
// settings-reference — the SwiftUI reference of crates/ntakker-settings-ui.
//
// Compiles the ORIGINAL Swift sources of untype studio's NtakkerCore and
// NtakkerSettingsUI, unchanged (`Sources/NtakkerCore` and
// `Sources/NtakkerSettingsUI` are symbolic links into `../untype-studio-s`,
// the technique of `test_scripts/swift-reference`), and shows the real
// Settings panes in a window through the executable `settingsref`.
// Dependencies and pins are those of `../untype-studio-s/Package.swift`.
import PackageDescription

let package = Package(
    name: "settings-reference",
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "settingsref", targets: ["settingsref"]),
    ],
    dependencies: [
        .package(url: "https://github.com/apple/swift-argument-parser", from: "1.5.0"),
        .package(url: "https://github.com/apple/swift-log", from: "1.5.4"),
        .package(url: "https://github.com/argmaxinc/argmax-oss-swift.git", exact: "0.18.0"),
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
            name: "NtakkerSettingsUI",
            dependencies: [
                "NtakkerCore",
                .product(name: "Logging", package: "swift-log"),
            ],
            path: "Sources/NtakkerSettingsUI"
        ),
        .executableTarget(
            name: "settingsref",
            dependencies: ["NtakkerCore", "NtakkerSettingsUI"],
            path: "Sources/settingsref"
        ),
    ],
    swiftLanguageModes: [.v5]
)
