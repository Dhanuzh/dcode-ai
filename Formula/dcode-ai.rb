# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.9"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.9/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "366130c392dedbd39583112c27ea09a7d9a240792f1e82b745c340ef80ffdbe9"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.9/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "3aee62c2bd585dfd2336b8f76b7ec1bd56ba49bb395c1400c649455644de1fdd"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.9/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "7b43c58d71a1b74e0d04f849cc656cd29d40ea260d14911344b9d8ab3a1e7e60"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.9/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "43e25e6fe99f81fd9fa970fe617c48b5754f46db17c65c8482a97e27b094dce1"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
