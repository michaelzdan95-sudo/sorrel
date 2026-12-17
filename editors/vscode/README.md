# Sorrel for VS Code

- **Colors** for Sorrel code in `.sor` files.
- **Problems as you type**: the same messages as `sorrel check`, with their
  help lines, underlined in the code and listed in the Problems panel.
- **Format Document** (Shift+Alt+F, or Format on Save) uses `sorrel fmt`.
- **Run**, **Test** and **Debug** buttons and commands (Ctrl+Shift+P, then type
  "Sorrel"). Debug runs `sorrel debug` in a terminal: step line by line and
  look at variables.
- **Snippets**: type `fn`, `struct`, `enum`, `impl`, `match`, `for` or `test`.

## Install

1. Install Sorrel itself (see the main README): on macOS or Linux,
   `curl -fsSL https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.sh | sh`.
2. Download `sorrel-vscode.vsix` from the
   [releases page](https://github.com/michaelzdan95-sudo/sorrel/releases).
3. Run `code --install-extension sorrel-vscode.vsix`, or in VS Code open the
   Extensions view, click `...`, and choose **Install from VSIX**.

To build the extension yourself: `cd editors/vscode`, then
`npx @vscode/vsce package`. To try changes without packaging, open this
folder in VS Code and press F5.

If `sorrel` isn't on your PATH, open Settings, search for "sorrel path", and
give the full path, such as `/home/ada/.sorrel/bin/sorrel`.

## Settings

| Setting | Default | |
|---|---|---|
| `sorrel.path` | `sorrel` | The `sorrel` program to use |
| `sorrel.checkWhileTyping` | `true` | Look for problems while typing, not only on save |
