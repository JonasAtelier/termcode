# fish completion for termcode (files and folders complete by default).
# TODO: api, mcp, ext, font, --new, --headless are not completed here yet: add them once fish can verify it.
complete -c termcode -l tab -d 'Open in a Code tab of this herdr workspace'
complete -c termcode -l default-config -d 'Print the default settings.json'
complete -c termcode -s V -l version -d 'Print the version'
complete -c termcode -s h -l help -d 'Print the usage'
