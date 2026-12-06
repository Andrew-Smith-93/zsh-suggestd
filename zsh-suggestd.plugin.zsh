# Zsh plugin-manager entrypoint (Oh My Zsh, Zinit, Zim, Antigen, Sheldon, Prezto)
typeset -g _ZSH_SUGGESTD_PLUGIN_DIR="${0:A:h}"
if [[ -r "${_ZSH_SUGGESTD_PLUGIN_DIR}/contrib/zsh-suggestd.zsh" ]]; then
  source "${_ZSH_SUGGESTD_PLUGIN_DIR}/contrib/zsh-suggestd.zsh"
fi
unset _ZSH_SUGGESTD_PLUGIN_DIR
