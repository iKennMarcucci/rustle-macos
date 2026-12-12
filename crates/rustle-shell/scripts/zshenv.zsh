if [[ -n ${RUSTLE_USER_ZDOTDIR+set} ]]; then
  builtin export ZDOTDIR=$RUSTLE_USER_ZDOTDIR
else
  builtin unset ZDOTDIR
fi
builtin unset RUSTLE_USER_ZDOTDIR
typeset -g __rustle_nonce=${RUSTLE_NONCE-} __rustle_aliases=${RUSTLE_ALIASES-}
builtin unset RUSTLE_NONCE RUSTLE_ALIASES

if [[ -o interactive && -n $__rustle_nonce ]]; then
  typeset -gi __rustle_running=0 __rustle_started=0
  typeset -g __rustle_fingerprint= __rustle_aliases_text=
  typeset -ga __rustle_aliases_names=()
  typeset -g POWERLEVEL9K_INSTANT_PROMPT=off

  __rustle_hex() {
    emulate -L zsh
    setopt no_multibyte
    REPLY=
    (( $#1 )) || return 0
    builtin printf -v REPLY '%02x' "'"${^${(s::)1}}
  }

  __rustle_mark() {
    emulate -L zsh
    local REPLY
    __rustle_hex "$2"
    builtin printf '\e]7777;%s;%s;%s\a' "$__rustle_nonce" "$1" "$REPLY"
  }

  __rustle_metadata() {
    local comments=$options[interactivecomments] autocd=$options[autocd]
    emulate -L zsh
    local us=$'\x1f' rs=$'\x1e' fingerprint record name
    fingerprint="${#functions} ${(j: :)${(@kv)aliases}} ${(j: :)${(@k)saliases}} $comments$autocd $PATH $HISTFILE"
    [[ $fingerprint == "$__rustle_fingerprint" ]] && return
    __rustle_fingerprint=$fingerprint
    record=
    for name in ${(k)aliases}; do record+="a$us$name$us${aliases[$name]}$rs"; done
    for name in ${(k)functions}; do [[ $name == __rustle_* ]] || record+="f$us$name$rs"; done
    for name in ${(k)builtins}; do record+="b$us$name$rs"; done
    for name in $reswords; do record+="r$us$name$rs"; done
    for name in ${(k)saliases}; do record+="s$us$name$rs"; done
    [[ $comments == on ]] && record+="o${us}comments$rs"
    [[ $autocd == on ]] && record+="o${us}autocd$rs"
    record+="p$us$PATH$rs"
    [[ -n $HISTFILE ]] && record+="h$us$HISTFILE$rs"
    __rustle_mark M "$record"
  }

  __rustle_aliases_parse() {
    builtin unfunction __rustle_aliases_check 2>/dev/null
    functions[__rustle_aliases_check]=$1 2>/dev/null
    local parsed=$+functions[__rustle_aliases_check]
    builtin unfunction __rustle_aliases_check 2>/dev/null
    (( parsed ))
  }

  __rustle_aliases_sync() {
    emulate -L zsh
    [[ -n $__rustle_aliases ]] || return 0
    local text= line name
    [[ -f $__rustle_aliases && -r $__rustle_aliases ]] && text=$(<$__rustle_aliases)
    [[ $text == "$__rustle_aliases_text" ]] && return 0
    [[ $1 == submit ]] && ! __rustle_aliases_parse "$text" && return 0
    __rustle_aliases_text=$text
    for name in $__rustle_aliases_names; do
      builtin unalias -- $name 2>/dev/null
    done
    __rustle_aliases_names=()
    for line in ${(f)text}; do
      [[ $line == 'alias '*=* ]] || continue
      name=${${line#alias }%%=*}
      [[ -n $name && $name != [-+]* && $name != *[^A-Za-z0-9_.+:@,%-]* ]] && __rustle_aliases_names+=($name)
    done
    [[ -n $text ]] && builtin source $__rustle_aliases
    return 0
  }

  __rustle_report() {
    __rustle_mark P "$PWD"
    __rustle_metadata
  }

  __rustle_prompt() {
    PS1= RPS1= PS2= PROMPT_EOL_MARK=
    builtin unsetopt prompt_sp correct correct_all
  }

  __rustle_hooks() {
    precmd_functions=(__rustle_precmd ${precmd_functions:#(__rustle_precmd|__rustle_prompt|__rustle_start)} __rustle_prompt)
    (( ${preexec_functions[(Ie)__rustle_preexec]} )) || preexec_functions+=(__rustle_preexec)
  }

  __rustle_widget_hooks() {
    [[ ${widgets[zle-line-init]-} == user:azhw:zle-line-init ]] && return
    builtin autoload -Uz add-zle-hook-widget
    add-zle-hook-widget -d line-init __rustle_line_init
    add-zle-hook-widget line-init __rustle_line_init
  }

  __rustle_clear() {
    __rustle_mark L ''
    command clear "$@"
  }

  __rustle_start() {
    (( __rustle_started )) && return
    __rustle_started=1
    __rustle_hooks
    __rustle_widget_hooks
    __rustle_keys
    (( ${+functions[clear]} || ${+aliases[clear]} )) || functions[clear]='__rustle_clear "$@"'
    __rustle_mark R "zsh $ZSH_VERSION"
    __rustle_aliases_sync
    __rustle_report
    __rustle_prompt
  }

  __rustle_precmd() {
    local code=$?
    if (( __rustle_running )); then
      __rustle_running=0
      __rustle_mark D $code
    fi
    __rustle_aliases_sync
    __rustle_report
    __rustle_hooks
    __rustle_widget_hooks
    __rustle_keys
  }

  __rustle_preexec() {
    __rustle_running=1
    __rustle_mark C "${1:-$3}"
  }

  __rustle_submit() {
    emulate -L zsh
    local text
    zle .bracketed-paste text
    BUFFER=$text
    __rustle_aliases_sync submit
    zle .accept-line
  }

  __rustle_keys() {
    emulate -L zsh
    local map
    for map in emacs viins vicmd main; do
      builtin bindkey -M $map '\e[5999~' __rustle_submit
    done
  }

  __rustle_line_init() {
    __rustle_start
    __rustle_hooks
    if [[ -n $PS1$RPS1 ]]; then
      __rustle_prompt
      zle .reset-prompt
      zle -R
    fi
    __rustle_mark B ''
  }

  builtin autoload -Uz add-zsh-hook
  add-zsh-hook precmd __rustle_start
  builtin zmodload -i zsh/sched && sched +0 __rustle_start
  zle -N __rustle_submit
  __rustle_widget_hooks
fi

if [[ -f ${ZDOTDIR:-$HOME}/.zshenv ]]; then
  builtin source ${ZDOTDIR:-$HOME}/.zshenv
fi
