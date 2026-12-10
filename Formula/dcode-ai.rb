# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.6"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.6/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "1d1451a6b3062a3eb14f182d3b292a23b8a2560dcc12e069ee6df0d171ec5c39"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.6/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "b6c5cb5b5f9d369aa7462c3e1b8010b90b3ab8b8cb8f33fedfcd8545bb8aef40"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.6/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "039e89e0a7ab76f760ad3faa53819547e71dbba707a983aa0c7602872f52d1b7"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.6/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "522f9af82a99208f7fd10d87245cb1903083fed50c521a530057dfabb25f39fd"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
