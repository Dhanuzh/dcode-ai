# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.4"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.4/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "b4b8e0abcaa91c2d488996f544ce3dad807f4eb733b31e2036d5aca1bfdd0b38"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.4/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "dd1cc06788fa8ed4f458ffdcc285ee248cc239b4dd28c5aadc9eb3f627e35243"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.4/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3fc7b04ac0d305f34aaa13d0788733d1dd854bf96c01f25e9941c0bb33a9d077"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.4/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "1966b86f8bb05794bd56c99b69c2878968eb77af0fbb218a78923030baf87941"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
