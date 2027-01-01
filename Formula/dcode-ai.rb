# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.25"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.25/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "f99caa239c26cc5e2745bfb8f6c637a0610af818c666f1158c596ec6dd444882"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.25/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "2dad336b30c5847e036467a185186159b8d2b5f59c1f22872ae2eabbb8a4a017"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.25/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "c85ffdfed3ab85cdce6ed3d46ef0a4ee233ef3a9ccf07001e03c4cd69cf5cf06"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.25/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "167a5ee9f16b346318dc9eda54591bb2892132a679ea7880c54f9e61f0c61650"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
