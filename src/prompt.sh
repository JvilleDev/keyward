# Starts the user's login shell with the same prompt on every server.
# No file of theirs is written. Colors are ANSI ones, so the theme decides them.

# A server runs a requested command without its welcome message, so show it here.
[ -e "$HOME/.hushlogin" ] || cat /run/motd.dynamic /etc/motd 2>/dev/null

shell=${SHELL:-/bin/sh}
case ${shell##*/} in
bash)
# bash reads PROMPT_COMMAND from the environment and runs it after the startup
# files. Only the first prompt is set, so later changes such as a venv survive.
PROMPT_COMMAND=$(cat <<'EOF'
if [ -z "$KEYWARD_PROMPT" ]; then
  KEYWARD_PROMPT=1
  if [ "$EUID" = 0 ]; then
    PS1='\[\e[1;31m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ '
  else
    PS1='\[\e[1;32m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ '
  fi
fi
EOF
)
export PROMPT_COMMAND
;;
zsh)
# zsh takes no prompt from the environment: a throwaway startup directory hooks
# the first prompt, removes itself and hands over to the user's own files.
if dir=$(mktemp -d 2>/dev/null) && cat >"$dir/.zshenv" <<'EOF'
command rm -rf -- "$KEYWARD_DIR"
if [[ -n $KEYWARD_ZDOTDIR ]]; then ZDOTDIR=$KEYWARD_ZDOTDIR; else unset ZDOTDIR; fi
unset KEYWARD_DIR KEYWARD_ZDOTDIR
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source "${ZDOTDIR:-$HOME}/.zshenv"
if [[ -o interactive ]]; then
  keyward_prompt() {
    PROMPT='%B%(!.%F{red}.%F{green})%n@%m%f%b:%B%F{blue}%~%f%b%(!.#.$) '
    precmd_functions=(${precmd_functions:#keyward_prompt})
  }
  precmd_functions+=(keyward_prompt)
fi
EOF
then
  KEYWARD_DIR=$dir KEYWARD_ZDOTDIR=$ZDOTDIR ZDOTDIR=$dir
  export KEYWARD_DIR KEYWARD_ZDOTDIR ZDOTDIR
fi
;;
esac
exec "$shell" -l
