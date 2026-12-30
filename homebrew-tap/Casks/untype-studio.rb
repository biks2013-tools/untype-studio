cask "untype-studio" do
  version "0.14.0"
  sha256 "73dbd062920122472a0dcedc6d8c4b37331aa741f717ea8e549891768db81310"

  url "https://github.com/biks2013-tools/untype-studio/releases/download/v#{version}/untype-studio-#{version}.zip"
  name "untype studio"
  desc "Explore recordings: transcripts, playback, cuts, Q&A and minutes"
  homepage "https://github.com/biks2013-tools/untype-studio"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: :tahoe

  app "untype-studio.app"

  uninstall quit: "com.giorgosmarinos.untype-studio"

  zap trash: [
    "~/Library/Preferences/com.giorgosmarinos.untype-studio.plist",
    "~/Library/Saved Application State/com.giorgosmarinos.untype-studio.savedState",
  ]

  caveats <<~EOS
    untype studio opens the recordings in one folder (UNTYPE_STUDIO_RECORDINGS_DIR).
    Its settings are in ~/.tool-agents/untype-studio/.env
    (Ask provider, keys, echo filter).
  EOS
end
