// Sorrel for VS Code: problems as you type, formatting, and commands to run,
// test and debug a file. Everything goes through the `sorrel` program:
//   sorrel check --json --stdin <file>   problems, one JSON object per line
//   sorrel fmt --stdin                   the formatted code
//   sorrel run / test / debug <file>     in a terminal
"use strict";
const vscode = require("vscode");
const { spawn } = require("child_process");
const path = require("path");
const fs = require("fs");
const os = require("os");

let problems;
const timers = new Map();
const running = new Map();

/**
 * The full path of the `sorrel` program: the `sorrel.path` setting if it's a
 * path, else the first `sorrel` on the PATH, else where the installer puts it
 * (~/.sorrel/bin), which VS Code may not have on its PATH when it was started
 * before Sorrel was installed, or from the macOS Dock.
 */
function sorrelPath() {
  const setting = vscode.workspace.getConfiguration("sorrel").get("path") || "sorrel";
  if (setting.includes("/") || setting.includes("\\")) return setting.replace(/^~(?=[\/\\])/, os.homedir());
  const names = process.platform === "win32" ? [setting + ".exe", setting] : [setting];
  const dirs = (process.env.PATH || "").split(path.delimiter).filter(Boolean);
  dirs.push(path.join(os.homedir(), ".sorrel", "bin"));
  for (const dir of dirs) {
    for (const name of names) {
      const full = path.join(dir, name);
      try {
        if (fs.statSync(full).isFile()) return full;
      } catch {
        // not here
      }
    }
  }
  return setting;
}

/** Run `sorrel args...` with `input` on stdin; resolves to { code, stdout, stderr }. */
function runSorrel(args, input, cwd) {
  return new Promise(resolve => {
    let child;
    try {
      child = spawn(sorrelPath(), args, { cwd });
    } catch (e) {
      resolve({ code: -1, stdout: "", stderr: String(e), missing: true });
      return;
    }
    let stdout = "", stderr = "";
    child.stdout.on("data", d => (stdout += d));
    child.stderr.on("data", d => (stderr += d));
    child.on("error", e => resolve({ code: -1, stdout, stderr: String(e), missing: e.code === "ENOENT" }));
    child.on("close", code => resolve({ code, stdout, stderr }));
    child.stdin.end(input);
  });
}

let warnedMissing = false;
function warnMissing() {
  if (warnedMissing) return;
  warnedMissing = true;
  vscode.window
    .showWarningMessage(
      "Sorrel: couldn't find the `sorrel` program. Install it (see the Sorrel README) and restart VS Code, or give its full path in the `sorrel.path` setting.",
      "Open Settings"
    )
    .then(choice => {
      if (choice) vscode.commands.executeCommand("workbench.action.openSettings", "sorrel.path");
    });
}

function toRange(doc, d) {
  // Sorrel counts lines and columns from 1, in characters.
  const start = new vscode.Position(Math.max(0, d.line - 1), Math.max(0, d.col - 1));
  let end = new vscode.Position(Math.max(0, d.end_line - 1), Math.max(0, d.end_col - 1));
  if (end.isBeforeOrEqual(start)) end = doc.lineAt(start.line).range.end;
  return new vscode.Range(start, end);
}

async function check(doc) {
  if (doc.languageId !== "sorrel" || doc.uri.scheme !== "file") return;
  const file = doc.uri.fsPath;
  const version = doc.version;
  running.set(file, version);
  const r = await runSorrel(["check", "--json", "--stdin", path.basename(file)], doc.getText(), path.dirname(file));
  if (running.get(file) !== version) return; // a newer check is on its way
  if (r.missing) return warnMissing();
  const name = path.basename(file);
  const list = [];
  for (const line of r.stdout.split("\n")) {
    if (!line.trim().startsWith("{")) continue;
    let d;
    try {
      d = JSON.parse(line);
    } catch {
      continue;
    }
    // Problems in other files (modules this one uses) are shown at the top.
    const here = d.file === name;
    const range = here ? toRange(doc, d) : new vscode.Range(0, 0, 0, 0);
    let message = here ? d.message : `${d.file}:${d.line}: ${d.message}`;
    if (d.label) message += `\n${d.label}`;
    if (d.help) message += `\nhelp: ${d.help}`;
    if (d.notes) message += `\nnote: ${d.notes}`;
    const diag = new vscode.Diagnostic(
      range,
      message,
      d.severity === "warning" ? vscode.DiagnosticSeverity.Warning : vscode.DiagnosticSeverity.Error
    );
    diag.source = "sorrel";
    diag.relatedInformation = (d.related || [])
      .filter(x => x.file === name)
      .map(x => new vscode.DiagnosticRelatedInformation(new vscode.Location(doc.uri, toRange(doc, x)), x.label));
    list.push(diag);
  }
  problems.set(doc.uri, list);
}

function checkSoon(doc) {
  if (doc.languageId !== "sorrel") return;
  clearTimeout(timers.get(doc.uri.toString()));
  timers.set(doc.uri.toString(), setTimeout(() => check(doc), 300));
}

const formatter = {
  async provideDocumentFormattingEdits(doc) {
    const r = await runSorrel(["fmt", "--stdin"], doc.getText(), path.dirname(doc.uri.fsPath));
    if (r.missing) {
      warnMissing();
      return [];
    }
    if (r.code !== 0) {
      vscode.window.setStatusBarMessage("Sorrel: fix the problems first, then format", 4000);
      return [];
    }
    const all = new vscode.Range(0, 0, doc.lineCount, 0);
    return [vscode.TextEdit.replace(all, r.stdout)];
  },
};

let terminal;
/**
 * Run `sorrel <command> <file>` in a terminal of its own. The terminal starts
 * the `sorrel` program directly, in the file's folder, instead of typing a
 * command into a shell: shells disagree about `&&` and quoting (Windows
 * PowerShell 5 has no `&&`), and this way none is involved. The output stays
 * on screen when the program ends.
 */
async function inTerminal(command) {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.languageId !== "sorrel") {
    vscode.window.showInformationMessage("Open a .sor file first.");
    return;
  }
  if (editor.document.isDirty) await editor.document.save();
  const file = editor.document.uri.fsPath;
  const program = sorrelPath();
  if (!path.isAbsolute(program)) {
    warnedMissing = false;
    return warnMissing();
  }
  if (terminal) terminal.dispose();
  terminal = vscode.window.createTerminal({
    name: `Sorrel: ${command} ${path.basename(file)}`,
    shellPath: program,
    shellArgs: [command, path.basename(file)],
    cwd: path.dirname(file),
  });
  terminal.show();
}

function activate(context) {
  problems = vscode.languages.createDiagnosticCollection("sorrel");
  context.subscriptions.push(
    problems,
    vscode.workspace.onDidOpenTextDocument(check),
    vscode.workspace.onDidSaveTextDocument(check),
    vscode.workspace.onDidChangeTextDocument(e => {
      if (vscode.workspace.getConfiguration("sorrel").get("checkWhileTyping")) checkSoon(e.document);
    }),
    vscode.workspace.onDidCloseTextDocument(doc => problems.delete(doc.uri)),
    vscode.window.onDidCloseTerminal(t => {
      if (t === terminal) terminal = undefined;
    }),
    vscode.languages.registerDocumentFormattingEditProvider("sorrel", formatter),
    vscode.commands.registerCommand("sorrel.run", () => inTerminal("run")),
    vscode.commands.registerCommand("sorrel.test", () => inTerminal("test")),
    vscode.commands.registerCommand("sorrel.debug", () => inTerminal("debug"))
  );
  vscode.workspace.textDocuments.forEach(check);
}

function deactivate() {}

module.exports = { activate, deactivate };
