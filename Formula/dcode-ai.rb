# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.18"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.18/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "8c32091147e9e003a851c5816e6a4ed66e3dc201bc4a15d93f92b6c44d945a6e"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.18/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "1e8c284b744cc62ff0294122be678ebe081acb0ac65a2d9df5c9ff19349ca376"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.18/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "7a50cbe7d50fd8e1b7660cf7417b400a88ed2da60ac3fc3db36b99047afc0ac4"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.18/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "0aa625c4a981a990de852fb83329d3498954af060155fe13a2631c05fbe07dfb"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
