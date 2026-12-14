# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.10"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.10/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "999c14aa043415787da1485fb4dafd2e4e14ed19eab2741a5d47447b8c213cea"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.10/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "51647aee6ff8b9429360dc84d2a00e53fbe4298e5dba94bbaf6dc22512c49684"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.10/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "5b2cee4cd3805a5c2ea3807ffe638eb0fc0f1f4d152ad74e13f4d73d58f2ac82"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.10/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "cf0bd34e1215758c62357683d8c1b6b4e34354e6f1b58f21c53bc8448eee4603"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
