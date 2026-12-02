# bash completion for termcode: its options and commands, else files and folders.
_termcode() {
    local cur=${COMP_WORDS[COMP_CWORD]} prev=${COMP_WORDS[COMP_CWORD-1]} words='' files=''
    local opts='--tab --new --headless --api-stdio --default-config --version --help -V -h'
    case $COMP_CWORD:${COMP_WORDS[1]} in
    1:*)
        if [[ $cur == -* ]]; then
            words=$opts
        else
            words='api mcp ext font' files=1
        fi ;;
    2:api) words='ls --to --skill --help' ;;
    2:ext) words='install list remove new --skill --help' ;;
    2:font) words='install list remove set --help' ;;
    *:api | *:mcp) [[ $cur == -* ]] && words='--to --help' ;;
    *:ext) [[ $cur == -* ]] && words='--link --yes -y' ;;
    *:font)
        if [[ $prev == --terminal ]]; then
            words='ghostty kitty'
        elif [[ $cur == -* ]]; then
            words='--size --terminal --yes -y'
        elif [[ $prev == install ]]; then
            words=termcode-mono files=1
        fi ;;
    *) [[ $cur == -* ]] && words=$opts ;;
    esac
    if [[ $files ]]; then
        compopt -o filenames
        mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur"; compgen -f -- "$cur")
    elif [[ $words ]]; then
        COMPREPLY=($(compgen -W "$words" -- "$cur"))
    fi
}
complete -o default -F _termcode termcode
