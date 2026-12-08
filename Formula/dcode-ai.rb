# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.1/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "6b56e33f51c77ae8ae299b02957ea373700fde75cfe6c92d2c7c1cc8517403ca"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.1/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "66abe840fb43318c8d9cf7f607553f7a0a1ba66f50024ec477f3c78afb977373"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.1/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3c3e94398cf1c303c2ec8df66025f99aabbc0cc74c36505c56eff7f5d3853104"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.1/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "7636780ac82a0dc733dd21c3f429c6bf9f13074d6aba2f753dad2004e998c0e6"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
