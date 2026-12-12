__rustle_nonce=${RUSTLE_NONCE-}
__rustle_aliases=${RUSTLE_ALIASES-}
unset RUSTLE_NONCE RUSTLE_ALIASES

if [ -n "$__rustle_nonce" ]; then
  __rustle_running=
  __rustle_at_prompt=
  __rustle_fingerprint=
  __rustle_static=
  __rustle_user_debug=
  __rustle_user_exit=
  __rustle_captured=
  __rustle_history_line=
  __rustle_history_number=
  __rustle_history_known=
  __rustle_aliases_text=
  __rustle_aliases_names=

  __rustle_hex() {
    local LC_ALL=C
    local text=$1
    local length=${#text} index=0 code
    REPLY=
    if [ "$length" -gt 512 ]; then
      REPLY=$(builtin printf '%s' "$text" | /usr/bin/od -An -v -tx1 | /usr/bin/tr -d ' \n')
      return
    fi
    while [ "$index" -lt "$length" ]; do
      builtin printf -v code '%d' "'${text:index:1}"
      builtin printf -v REPLY '%s%02x' "$REPLY" $(( code & 255 ))
      index=$(( index + 1 ))
    done
  }

  __rustle_mark() {
    local REPLY
    __rustle_hex "$2"
    builtin printf '\033]7777;%s;%s;%s\007' "$__rustle_nonce" "$1" "$REPLY"
  }

  __rustle_metadata() {
    local us=$'\037' rs=$'\036' aliases functions options= fingerprint record name line value
    aliases=$(builtin alias -p)
    functions=$(builtin compgen -A function)
    builtin shopt -q autocd 2>/dev/null && options="o${us}autocd$rs"
    fingerprint="$aliases$us$functions$us$options$us$PATH$us${HISTFILE-}"
    [ "$fingerprint" = "$__rustle_fingerprint" ] && return
    __rustle_fingerprint=$fingerprint
    record=
    while IFS= read -r line; do
      case $line in
        alias\ *=*) ;;
        *) continue ;;
      esac
      line=${line#alias }
      name=${line%%=*}
      eval "value=${line#*=}"
      record="${record}a$us$name$us$value$rs"
    done <<< "$aliases"
    while IFS= read -r name; do
      case $name in
        __rustle_*|'') ;;
        *) record="${record}f$us$name$rs" ;;
      esac
    done <<< "$functions"
    record="$record${__rustle_static}${options}p$us$PATH$rs"
    [ -n "${HISTFILE-}" ] && record="${record}h$us$HISTFILE$rs"
    __rustle_mark M "$record"
  }

  __rustle_aliases_sync() {
    local code=$? text= line name IFS=$' \t\n'
    [ -n "$__rustle_aliases" ] || return $code
    if [ -f "$__rustle_aliases" ] && [ -r "$__rustle_aliases" ]; then
      IFS= builtin read -r -d '' text < "$__rustle_aliases"
    fi
    [ "$text" = "$__rustle_aliases_text" ] && return $code
    if [ "$1" = submit ] && [ -n "$text" ] && ! BASH_ENV= "$BASH" -n "$__rustle_aliases" 2>/dev/null; then
      return $code
    fi
    __rustle_aliases_text=$text
    for name in $__rustle_aliases_names; do
      builtin unalias -- "$name" 2>/dev/null
    done
    __rustle_aliases_names=
    while IFS= builtin read -r line; do
      case $line in
        alias\ *=*) ;;
        *) continue ;;
      esac
      name=${line#alias }
      name=${name%%=*}
      case $name in
        ''|[-+]*|*[!A-Za-z0-9_.+:@,%-]*) ;;
        *) __rustle_aliases_names="$__rustle_aliases_names $name" ;;
      esac
    done <<< "$text"
    [ -n "$text" ] && builtin . "$__rustle_aliases"
    return $code
  }

  __rustle_capture() {
    __rustle_captured=$2
  }

  __rustle_trap_body() {
    __rustle_captured=
    if [ -n "$1" ]; then
      eval "__rustle_capture ${1#trap }"
    fi
    REPLY=$__rustle_captured
  }

  __rustle_latest_history() {
    local line
    line=$(HISTTIMEFORMAT= builtin history 1)
    line=${line#"${line%%[! ]*}"}
    __rustle_history_line=$line
    REPLY=${line%%[!0-9]*}
  }

  __rustle_new_history() {
    local line number
    __rustle_latest_history
    number=$REPLY
    REPLY=
    if [ -n "$number" ] && [ "$number" != "$__rustle_history_number" ]; then
      __rustle_history_number=$number
      line=${__rustle_history_line#"$number"}
      line=${line#?}
      REPLY=${line# }
    fi
  }

  __rustle_command_text() {
    __rustle_new_history
    [ -n "$REPLY" ] || REPLY=$BASH_COMMAND
  }

  __rustle_debug() {
    [ -n "$COMP_LINE" ] && return
    [ -n "$__rustle_at_prompt" ] || return
    __rustle_at_prompt=
    case $BASH_COMMAND in
      __rustle_precmd*) return ;;
    esac
    __rustle_running=1
    local REPLY
    __rustle_command_text
    __rustle_mark C "$REPLY"
  }

  __rustle_debug_trap() {
    case $BASH_COMMAND in
      __rustle_aliases_sync*) return ;;
    esac
    __rustle_debug
    if [ -n "$__rustle_user_debug" ]; then
      eval "$__rustle_user_debug"
    fi
  }

  __rustle_wrap_prompt_command() {
    case $PROMPT_COMMAND in
      __rustle_precmd*) ;;
      *) PROMPT_COMMAND="__rustle_precmd${PROMPT_COMMAND:+
$PROMPT_COMMAND}" ;;
    esac
    case $PROMPT_COMMAND in
      *__rustle_ready) ;;
      *) PROMPT_COMMAND="$PROMPT_COMMAND
__rustle_ready" ;;
    esac
  }

  __rustle_precmd() {
    local code=$? REPLY
    if [ -n "$__rustle_running" ]; then
      __rustle_running=
      __rustle_mark D "$code"
    elif [ -n "$__rustle_history_known" ]; then
      __rustle_new_history
      if [ -n "$REPLY" ]; then
        __rustle_mark E "$REPLY"
        __rustle_mark D "$code"
      fi
    fi
    __rustle_mark P "$PWD"
    __rustle_aliases_sync
    __rustle_metadata
    __rustle_wrap_prompt_command
    return $code
  }

  __rustle_ready() {
    local code=$? REPLY
    PS1=
    PS2=
    if [ -z "$__rustle_history_known" ]; then
      __rustle_history_known=1
      __rustle_latest_history
      __rustle_history_number=$REPLY
    fi
    __rustle_at_prompt=1
    __rustle_mark B ''
    return $code
  }

  __rustle_exit() {
    if [ -n "$__rustle_user_exit" ]; then
      eval "$__rustle_user_exit"
    fi
    if [ -r "$HOME/.bash_logout" ]; then
      . "$HOME/.bash_logout"
    fi
  }

  __rustle_clear() {
    __rustle_mark L ''
    command clear "$@"
  }

  __rustle_keys() {
    local map
    for map in emacs vi-insert; do
      builtin bind -m "$map" '"\e[5998~": kill-whole-line'
      builtin bind -m "$map" '"\e[5997~": quoted-insert'
    done
    builtin bind -m vi-command '"\e[5998~": "i\e[5998~"'
    for map in emacs vi-insert vi-command; do
      builtin bind -m "$map" -x '"\C-x\C-]": __rustle_aliases_sync submit "$_"'
    done
  }

  __rustle_run() {
    local __rustle_text=
    IFS= builtin read -r -d '' __rustle_text < "$1"
    command rm -f -- "$1"
    builtin history -s -- "$__rustle_text"
    builtin set --
    builtin eval "$__rustle_text"
  }

  __rustle_install() {
    local us=$'\037' rs=$'\036' name REPLY
    while IFS= read -r name; do
      __rustle_static="${__rustle_static}b$us$name$rs"
    done <<< "$(builtin compgen -b)"
    while IFS= read -r name; do
      __rustle_static="${__rustle_static}r$us$name$rs"
    done <<< "$(builtin compgen -k)"
    case $(builtin type -t clear) in
      alias|function) ;;
      *) eval 'clear() { __rustle_clear "$@"; }' ;;
    esac
    __rustle_trap_body "$__rustle_user_debug"
    __rustle_user_debug=$REPLY
    __rustle_trap_body "$__rustle_user_exit"
    __rustle_user_exit=$REPLY
    __rustle_wrap_prompt_command
    __rustle_keys
    __rustle_aliases_sync
    __rustle_mark R "bash $BASH_VERSION"
  }
fi

if [ -r /etc/profile ]; then
  . /etc/profile
fi
if [ -r "$HOME/.bash_profile" ]; then
  . "$HOME/.bash_profile"
elif [ -r "$HOME/.bash_login" ]; then
  . "$HOME/.bash_login"
elif [ -r "$HOME/.profile" ]; then
  . "$HOME/.profile"
fi

if [ -n "$__rustle_nonce" ]; then
  __rustle_user_debug=$(builtin trap -p DEBUG)
  __rustle_user_exit=$(builtin trap -p EXIT)
  __rustle_install
  builtin trap '__rustle_debug_trap "$_"' DEBUG
  builtin trap '__rustle_exit' EXIT
fi
