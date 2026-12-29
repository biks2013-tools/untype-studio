// swiftref — runs the ORIGINAL Swift implementation of untype studio on
// given inputs, so the Rust port can be compared with it.
//
//   swiftref <subcommand> [args]
//
// One file per subcommand under `Commands/`; every subcommand is listed in
// the table below. See ../../README.md ("Adding a subcommand").

import Foundation

/// The table of subcommands. Add a line here for a new one.
let subcommands: [Subcommand] = [
    aecSubcommand,
    echoProcessorSubcommand,
    kitTextSubcommand,
    kitNamingSubcommand,
    kitLibrarySubcommand,
    kitMetadataSubcommand,
    kitTranscriptSubcommand,
    kitCalendarSubcommand,
    kitSearchSubcommand,
    kitUpdaterSubcommand,
    askProviderSubcommand,
    askConfigSubcommand,
    askRequestSubcommand,
    askStreamSubcommand,
    providerFactorySubcommand,
    providerTranscribeSubcommand,
    httpRetrySubcommand,
    azureLanguageHintsSubcommand,
    kit2aDspSubcommand,
    kit2aOpsSubcommand,
    kit2bPromptsSubcommand,
    kit2bNotesSubcommand,
    kit2bChunkingSubcommand,
    kit2bMakeProviderSubcommand,
    appShellSubcommand,
    inspectorFormatSubcommand,
    detailFormatSubcommand,
    playerRenderSubcommand,
]

func printUsage() {
    var text = "usage: swiftref <subcommand> [args]\n\nsubcommands:\n"
    for command in subcommands {
        text += "  \(command.name) — \(command.summary)\n"
    }
    text += "\n`swiftref <subcommand> --help` prints the subcommand's arguments.\n"
    FileHandle.standardError.write(Data(text.utf8))
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard let name = arguments.first, name != "--help", name != "-h" else {
    printUsage()
    exit(arguments.isEmpty ? 64 : 0)
}
guard let command = subcommands.first(where: { $0.name == name }) else {
    FileHandle.standardError.write(Data("swiftref: unknown subcommand '\(name)'\n".utf8))
    printUsage()
    exit(64)
}
let rest = Array(arguments.dropFirst())
if rest.contains("--help") || rest.contains("-h") {
    print("usage: swiftref \(command.name) \(command.usage)")
    exit(0)
}
do {
    try command.run(rest)
} catch let error as UsageError {
    FileHandle.standardError.write(Data(
        "swiftref \(command.name): \(error.message)\nusage: swiftref \(command.name) \(command.usage)\n".utf8))
    exit(64)
} catch {
    FileHandle.standardError.write(Data("swiftref \(command.name): \(error)\n".utf8))
    exit(1)
}
