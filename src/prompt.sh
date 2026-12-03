# Starts the user's login shell and, as asked by the two KEYWARD variables set
# above, gives it Keyward's prompt (STYLE) and has it mark where each command
# starts and ends (BLOCKS, as OSC 133). No file of theirs is written. Colors are
# ANSI ones, so the theme decides them.
export KEYWARD_STYLE KEYWARD_BLOCKS

# A server runs a requested command without its welcome message, so show it here.
[ -e "$HOME/.hushlogin" ] || cat /run/motd.dynamic /etc/motd 2>/dev/null

shell=${SHELL:-/bin/sh}
case ${shell##*/} in
bash)
# bash reads PROMPT_COMMAND from the environment and runs it after the startup
# files. It sets things up at the first prompt, so later changes such as a venv
# survive.
KEYWARD_SETUP=$(cat <<'EOF'
if [ -z "$KEYWARD_READY" ]; then
  KEYWARD_READY=1
  if [ "$KEYWARD_STYLE" = 1 ]; then
    if [ "$EUID" = 0 ]; then
      PS1='\[\e[1;31m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ '
    else
      PS1='\[\e[1;32m\]\u@\h\[\e[0m\]:\[\e[1;34m\]\w\[\e[0m\]\$ '
    fi
  fi
  # PS0, which runs as a command starts, arrived in bash 4.4.
  if [ "$KEYWARD_BLOCKS" = 1 ] && [ $((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1])) -ge 404 ]; then
    keyward_status() { keyward_code=$?; return $keyward_code; }
    keyward_keep() { return $keyward_code; }
    keyward_mark() {
      printf '\033]133;D;%s\007' "$keyward_code"
      # No case here: old shells miscount its parentheses inside this block.
      [[ $PS1 == *'133;A'* ]] || PS1='\[\e]133;A\a\]'$PS1'\[\e]133;B\a\]'
    }
    PS0=$PS0'\e]133;C\a'
    # A shell started from this one has none of these functions.
    export -n PROMPT_COMMAND
    PROMPT_COMMAND="keyward_status
${PROMPT_COMMAND//'eval "$KEYWARD_SETUP"'/keyward_keep}
keyward_mark"
    keyward_code=0
    keyward_mark
  fi
fi
EOF
)
PROMPT_COMMAND='eval "$KEYWARD_SETUP"'
export KEYWARD_SETUP PROMPT_COMMAND
;;
zsh)
# zsh takes no prompt from the environment: a throwaway startup directory hooks
# the first prompt, removes itself and hands over to the user's own files.
if dir=$(mktemp -d 2>/dev/null) && cat >"$dir/.zshenv" <<'EOF'
command rm -rf -- "$KEYWARD_DIR"
if [[ -n $KEYWARD_ZDOTDIR ]]; then ZDOTDIR=$KEYWARD_ZDOTDIR; else unset ZDOTDIR; fi
unset KEYWARD_DIR KEYWARD_ZDOTDIR
typeset +x KEYWARD_STYLE KEYWARD_BLOCKS
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source "${ZDOTDIR:-$HOME}/.zshenv"
if [[ -o interactive ]]; then
  keyward_setup() {
    if [[ $KEYWARD_STYLE = 1 ]]; then
      PROMPT='%B%(!.%F{red}.%F{green})%n@%m%f%b:%B%F{blue}%~%f%b%(!.#.$) '
    fi
    precmd_functions=(${precmd_functions:#keyward_setup})
    if [[ $KEYWARD_BLOCKS = 1 ]]; then
      keyward_mark() {
        print -n "\e]133;D;$?\a"
        [[ $PROMPT == *'133;A'* ]] || PROMPT=$'%{\e]133;A\a%}'$PROMPT$'%{\e]133;B\a%}'
      }
      keyward_run() { print -n '\e]133;C\a' }
      precmd_functions+=(keyward_mark)
      preexec_functions+=(keyward_run)
      keyward_mark
    fi
  }
  precmd_functions+=(keyward_setup)
fi
EOF
then
  KEYWARD_DIR=$dir KEYWARD_ZDOTDIR=$ZDOTDIR ZDOTDIR=$dir
  export KEYWARD_DIR KEYWARD_ZDOTDIR ZDOTDIR
fi
;;
esac
exec "$shell" -l
