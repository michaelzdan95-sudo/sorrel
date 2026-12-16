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

The extension calls the `sorrel` program, so build that first:

```sh
git clone https://github.com/michaelzdan95-sudo/sorrel
cd sorrel
cargo build --release
```

Then install the extension from this folder:

```sh
cd editors/vscode
npx @vscode/vsce package      # makes sorrel-0.1.0.vsix
code --install-extension sorrel-0.1.0.vsix
```

(To try it without packaging, open this folder in VS Code and press F5.)

If `sorrel` isn't on your PATH, open Settings, search for "sorrel path", and
give the full path, such as `/home/ada/sorrel/target/release/sorrel`.

## Settings

| Setting | Default | |
|---|---|---|
| `sorrel.path` | `sorrel` | The `sorrel` program to use |
| `sorrel.checkWhileTyping` | `true` | Look for problems while typing, not only on save |
