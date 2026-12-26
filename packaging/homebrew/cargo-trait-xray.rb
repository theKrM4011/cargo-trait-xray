class CargoTraitXray < Formula
  desc "Deterministic Rust trait-bound root-cause compressor, borrow/lifetime visual timeline analyzer, TUI, and MCP server"
  homepage "https://github.com/3312keremini2011-cmd/cargo-trait-xray"
  version "0.2.0"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/3312keremini2011-cmd/cargo-trait-xray/releases/download/v#{version}/cargo-trait-xray-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_SHA256_AARCH64_APPLE_DARWIN"
    else
      url "https://github.com/3312keremini2011-cmd/cargo-trait-xray/releases/download/v#{version}/cargo-trait-xray-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_SHA256_X86_64_APPLE_DARWIN"
    end
  end

  on_linux do
    if Hardware::CPU.intel?
      url "https://github.com/3312keremini2011-cmd/cargo-trait-xray/releases/download/v#{version}/cargo-trait-xray-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_SHA256_X86_64_LINUX_GNU"
    end
  end

  def install
    bin.install "cargo-trait-xray"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/cargo-trait-xray --version")
  end
end
