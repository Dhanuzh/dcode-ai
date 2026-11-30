# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.1.2"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "cb14120f76f8c49ca3df4c9eddbde6df2a2a8be6628e58367eec59eda5bf2761"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "6dd04cc3de7808f45f5676384e45372d9c99bfcc007e5937f5ffceb535c195b1"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "1837644eae72ce887fc59ecd2259f8e61ab4a32aef9bbd1f7b2e4decbe9802a1"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "75133d527a7d6fc30a7085da6385702d132209335bf1ec019f4e7e557537d041"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
