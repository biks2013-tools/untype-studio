cask "untype-studio" do
  version "0.13.0"
  sha256 "c53eda35b68905af96c063f0df932db9219d8d44cc571ec8cd1022a310d77a7e"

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
