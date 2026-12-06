class ZshSuggestd < Formula
  desc "Visual terminal Command Builder TUI and preset-only autocomplete daemon"
  homepage "https://github.com/Andrew-Smith-93/zsh-suggestd"
  url "https://github.com/Andrew-Smith-93/zsh-suggestd/archive/refs/tags/v0.1.0.tar.gz"
  license "MIT"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
    (share/"zsh-suggestd").install "contrib/zsh-suggestd.zsh", "contrib/zsh-suggestd.bash", "contrib/zsh-suggestd.fish", "zsh-suggestd.plugin.zsh"
  end

  def caveats
    <<~EOS
      To enable in Zsh, add to ~/.zshrc:
        eval "$(zsh-suggestd init zsh)"
      For Bash (~/.bashrc):
        eval "$(zsh-suggestd init bash)"
      For Fish (~/.config/fish/config.fish):
        zsh-suggestd init fish | source
    EOS
  end

  test do
    assert_match "zsh-suggestd", shell_output("#{bin}/zsh-suggestd --version")
  end
end
