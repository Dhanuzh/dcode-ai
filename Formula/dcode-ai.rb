# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.5"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.5/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "f671055f768a32f270e7f69392130266ebfe768743fc83beb27da92d5510fc7c"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.5/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "471fc817063b3a01fdba5659a80994c6527e42605b88cf367113161909f0e356"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.5/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "2350cee33b9339bf938915fed9d76fb8af930fd9d9d665d84aeba5551efc5046"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.5/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "485eaa1d52106f3838e56808108848988cd82e744818314de7059f5d4316111a"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
