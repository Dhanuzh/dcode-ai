# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.7"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.7/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "c943a3ff2386540e6210a1bb488c05b5395121172f21f301d4215cde9d711ca6"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.7/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "e2ed15930bc775d9cf462c73d9698001cb34bdd3cf71c0d4211934a6c4344891"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.7/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "87de2365885375787206785e4b872556e5d387a12412722055bcff74e3aa9275"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.7/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "dfd277af25cf119d91c705c2a88cbeee996a4461b68aed6308158f484a3f7154"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
