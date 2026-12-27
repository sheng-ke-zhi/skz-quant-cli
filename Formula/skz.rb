class Skz < Formula
  desc "面向 AI Agent 的胜可知量化研究与实盘交易命令行工具"
  homepage "https://github.com/sheng-ke-zhi/skz-quant-cli"
  version "0.1.53"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/sheng-ke-zhi/skz-quant-cli/releases/download/v0.1.53/skz-aarch64-apple-darwin.tar.gz"
      sha256 "5f5fb9185e7d7d8044e5862080186578b4a5d8dd09e219c7ec0a5c1dff7df5c7"
    end
    on_intel do
      url "https://github.com/sheng-ke-zhi/skz-quant-cli/releases/download/v0.1.53/skz-x86_64-apple-darwin.tar.gz"
      sha256 "dd303055ca43adacc647c8175b3db8ec95b70cbfcc15d598a14bd8670a703f1a"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/sheng-ke-zhi/skz-quant-cli/releases/download/v0.1.53/skz-aarch64-unknown-linux-musl.tar.gz"
      sha256 "cbbbd3b8de1c5504aec29d6ce9e87e99457cd5d135d85c77a17a3201cbb179d6"
    end
    on_intel do
      url "https://github.com/sheng-ke-zhi/skz-quant-cli/releases/download/v0.1.53/skz-x86_64-unknown-linux-musl.tar.gz"
      sha256 "05bbfaf773e27f74b5b91014de11780ccab667a1c45114a35b41c878e584cfd4"
    end
  end

  def install
    libexec.install "skz", "plugins"
    bin.install_symlink libexec/"skz"
  end

  test do
    system "#{bin}/skz", "--version"
  end
end
