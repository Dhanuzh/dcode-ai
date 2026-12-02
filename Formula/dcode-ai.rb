# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.1.3"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.3/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "05df597a5efd6731d61b4c21157344423b7712b7292247aad4ae0c19392ced6a"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.3/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "5187259041c301de207e1ce6ead8a7f06830558bdaf1b0d61ef8794a3b64891b"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.3/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "9e019f70ae2ec855f70f09e6630c013b5a892ac3ff589e610ddcf84115ee04b8"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.3/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "5cffc38953b7b11d122da5e48633d64b3d2f18ab5321ab2d770fafff34e7a992"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
