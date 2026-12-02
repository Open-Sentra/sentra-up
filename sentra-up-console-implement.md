# SentraUp — Enterprise Interactive Console

## Technical implementation report

| Field | Value |
|---|---|
| Project | SentraUp / OpenSentra |
| Repository | https://github.com/Open-Sentra/sentra-up |
| Reference branch | `main` |
| Reference version | `v0.3.2` (Cargo.toml at the time of review) |
| Target | Enterprise interactive CLI / REPL |
| Language | Rust, Edition 2021 |
| Minimum Rust version | 1.89 (existing project requirement) |
| Platform | Linux, local terminal and SSH |
| License | GPL-3.0-only (existing license) |
| Document status | Proposed implementation specification |

---

## 1. Purpose and scope

SentraUp is a standalone tool for fetching OpenSentra engines from GitHub Releases, building them from source, packaging, verifying and installing them locally, and managing their systemd services.

Redesign the interactive console for operators. Preserve the existing command-line and REPL behavior. Use native terminal features for interactive choices and status displays when needed. A full-screen TUI and a graphical desktop application are outside the scope of this design.

### 1.1 Goals

- Use a consistent industrial design with a restrained color palette.
- Centralize rendering and assign colors by meaning.
- Offer clickable external links using OSC 8.
- Present the source directory and engine inventory clearly.
- Generate a categorized command reference.
- Complete commands, engine names and parameters, offer inline hints and support history search.
- Support keyboard-driven selection and explicit confirmations.
- Show measurable progress and actual operation outcomes.
- Support local TTYs, SSH, narrow screens, terminals without color and automation.
- Preserve engine acquisition, verification, security and authorization behavior.

### 1.2 Out of scope

- Introducing an engine installation or packaging protocol.
- Changing systemd services, Unix sockets, privilege elevation policy or distribution formats.
- Building a full-screen `ratatui` application, a web panel or a mouse-driven local command executor.
- Inferring whether an engine is running from the presence of its source repository.
- Changing public CLI parameters, exit codes or automation contracts.

---

## 2. Baseline and technical references

The review of the reference revision on `main` identified the following behavior.

| Component | Baseline behavior |
|---|---|
| `Cargo.toml` | Package version 0.3.2 uses `clap` 4 and `rustyline` 16. |
| `src/console.rs` | The REPL, dispatch, static help, ANSI `paint()`, history and initial acquisition choice share one module. |
| `src/console/banner.rs` | Five ASCII wordmarks use cache-backed rotation and terminal-width-dependent layout. |
| `Syntax::complete()` | Completes the first command word. Contextual suggestions stop at whitespace. |
| `Syntax::highlight()` | Uses distinct ANSI styles for commands, engines and flags. |
| `github()` | Prints the organization URL and calls `xdg-open` when appropriate. |
| `open()` | Checks for TTY, `TERM=dumb` and `NO_COLOR`. |
| `session()` | Renders the banner and source status, handles the initial `1` / `2` choice and runs the REPL. |
| `eval()` / `native()` | Parse with `clap`, call existing dispatch and invoke the installed CLI through `sudo` where required. |
| `tests/console-tty.py`, `tests/console.sh`, `tests/native.sh` | Existing test entry points to retain and extend. |

### Reference files

- [Cargo.toml](https://github.com/Open-Sentra/sentra-up/blob/main/Cargo.toml)
- [src/console.rs](https://github.com/Open-Sentra/sentra-up/blob/main/src/console.rs)
- [src/console/banner.rs](https://github.com/Open-Sentra/sentra-up/blob/main/src/console/banner.rs)
- [README.md](https://github.com/Open-Sentra/sentra-up/blob/main/README.md)
- [docs/ARCHITECTURE.md](https://github.com/Open-Sentra/sentra-up/blob/main/docs/ARCHITECTURE.md)

**Before implementation**, inspect `src/main.rs`, `src/acquire.rs`, `src/catalog.rs`, `src/service.rs` and their tests in the current checkout. Take exact signatures and command options from the code where this report did not verify them. The reference version identifies the baseline only.

---

## 3. Design system

### 3.1 Visual language

The design name is **SentraUp — Enterprise Console**.

- Use native terminal conventions, simple monospace typography and crisp rules.
- Avoid neon colors, gradients, emoji, blinking and decorative color.
- Show primary content in light gray, actions in steel blue and outcomes in their status colors.
- Generate ANSI codes in the terminal presentation layer.
- Leave the operator’s terminal background and font settings intact.
- Always include text labels such as `MISSING`, `OK` and `FAILED` so states are readable without color.
- Use English consistently in interface copy, examples and acceptance tests. The original design treated localization as a separate project decision.

### 3.2 Color palette

| Token | HEX (true color) | Use |
|---|---|---|
| `background_reference` | `#101419` | Reference terminal background, never forced |
| `primary` | `#CCD5DF` | Logo and primary text |
| `accent` | `#8CA9CD` | Commands, prompt, links and selected items |
| `secondary` | `#8E9AA8` | Metadata, descriptions and hints |
| `border` | `#343D47` | Separators |
| `success` | `#85B89B` | Successful operation |
| `warning` | `#C9AB72` | Missing source or warning |
| `error` | `#CE7B7B` | Failed operation or invalid command |

These true color values are references for dark terminals. Allow terminal defaults or ANSI fallback for contrast on light themes. Avoid blocking terminal queries for background detection.

| Color mode | Behavior |
|---|---|
| True Color | `38;2;R;G;B` foreground SGR |
| ANSI 256 | Predefined 256-color mapping |
| ANSI 16 | Standard terminal palette |
| Plain | Plain text without escape sequences |

### 3.3 Branding

- Select one of the five existing ASCII logos as the default corporate wordmark.
- Offer the previous rotation as an optional banner mode.
- In `compact` mode, display only the `SentraUp` wordmark.
- Read the version dynamically from `env!("CARGO_PKG_VERSION")`.
- Use `Enterprise Console` as the design name. It does not designate a paid license or a separate product edition.

---

## 4. Target screens

The terminal mockups illustrate layout. Actual screens get their version, engine states, paths and results at runtime.

### 4.1 Welcome screen

```text
  ____             _               _   _
 / ___|  ___ _ __ | |_ _ __ __ _  | | | |_ __
 \___ \ / _ \ '_ \| __| '__/ _` | | | | | '_ \
  ___) |  __/ | | | |_| | | (_| | | |_| | |_) |
 |____/ \___|_| |_|\__|_|  \__,_|  \___/| .__/
                                         |_|

 OpenSentra / Engine Deployment Console                  v0.3.2
 ────────────────────────────────────────────────────────────────
 GitHub ↗     Documentation ↗     Releases ↗     License ↗

 WORKSPACE
 Source directory     /work/sentra
 Local sources        0 / 4 available

 ENGINE                         SOURCE STATUS
 ────────────────────────────────────────────────────────────────
 sentra-control-plane           MISSING
 sentra-physics                 MISSING
 sentra-tap                     MISSING
 sentra-cartograph              MISSING
 ────────────────────────────────────────────────────────────────

 ACQUISITION
 [1] Download release           [2] Build from source
 [Enter] Continue to console

 Tab: complete   ↑↓: history   help: commands   exit: quit

 sentraup › _
```

Use `catalog` and the existing source detection for engine inventory. Reuse the result of each scan. Represent source presence as `AVAILABLE`, `MISSING` or `UNKNOWN`. Installation and systemd service state need separate data because source presence alone establishes neither.

Run only fast, local, read-only checks at startup. Release network requests, privilege prompts and installation wait for an explicit user action.

### 4.2 Help screen

```text
 sentraup › help

 COMMAND REFERENCE                                      v0.3.2
 ────────────────────────────────────────────────────────────────

 ACQUISITION & BUILD
   get                 Acquire engine packages
   plan                Display deployment plan
   inspect             Inspect local sources
   build               Build engines from source

 PACKAGE MANAGEMENT
   verify              Verify a package
   pack                Create a distribution package
   export-v2           Export deployment artifacts
   install             Install an engine package
   install-policy      Install host policy
   manager-config      Generate manager configuration

 SYSTEM MANAGEMENT
   setup               Configure management service
   status              Display engine service status
   start               Start engine services
   stop                Stop engine services
   enable              Enable boot-time activation
   disable             Disable boot-time activation
   run                 Run a package in foreground

 CONSOLE
   github              Open GitHub organization
   license             Display software license
   clear               Reset console session
   version             Display version
   help                Show command reference
   exit                Close console session

 ────────────────────────────────────────────────────────────────
 Usage: help <command> for detailed options
 sentraup › _
```

This view groups the existing help commands. Derive visible entries from `clap::CommandFactory` and the console-specific registry. Associate aliases such as `quit` with their command. Exclude hidden commands and commands that the REPL prevents from executing.

Preserve `help <command>`, `<command> --help`, `github --url` and `license --full`. Drive help and completion from the same source as commands are added or removed.

### 4.3 Interactive selection

```text
 ENGINE ACQUISITION
 Select an acquisition method.

 > Download from GitHub Releases
   Acquire precompiled engine packages

   Build from source
   Use local sources or clone missing repositories

   Continue to console
   Skip acquisition

 ↑ ↓ Navigate   Enter Select   Esc Cancel
```

The optional menu supplements the existing workflow. Accept direct commands at startup and preserve `1`, `2` and empty Enter. Take temporary control of the terminal when the user selects the menu or acquisition requires a choice. By default, Enter returns to the console without starting a download or installation.

### 4.4 Operation output

```text
 sentraup › get physics --from release

 ACQUIRING ENGINE
 ────────────────────────────────────────────────────────────────
 Engine       sentra-physics
 Source       GitHub Releases
 Target       linux-x86_64

 [ OK ] Resolving release metadata
 [ OK ] Downloading engine package
 [ OK ] Verifying package integrity
 [WAIT] Preparing installation

 Package verified. Installation has not been applied.
 Continue with installation? [y/N]
```

Show byte-based progress when the total download size is known.

```text
 [RUN ] Downloading package   [==============------] 70%  70/100 MiB
```

With an unknown total, show bytes received.

```text
 [RUN ] Downloading package   70 MiB received
```

The examples illustrate output. Report verification and installation success only after the operation succeeds. Package integrity establishes that the files match their inventory. Other security requirements need independent checks.

---

## 5. Architecture

### 5.1 Module layout

```text
src/
├── main.rs                       # Existing CLI definitions and dispatch
├── acquire.rs                    # Existing acquisition workflows
├── catalog.rs                    # Existing engine catalog
├── service.rs                    # Existing service management
├── console.rs                    # REPL orchestration and dispatch adapter
└── console/
    ├── banner.rs                 # Wordmark, compact layout and logo modes
    ├── capabilities.rs           # TTY, color, hyperlink and width detection
    ├── theme.rs                  # Semantic styles and fallbacks
    ├── renderer.rs               # Layout, table, status, header
    ├── hyperlink.rs              # OSC 8 and plain URL fallback
    ├── registry.rs               # CLI metadata and console command registry
    ├── help.rs                   # Categorized command reference
    ├── prompt.rs                 # Rustyline helper, hints, highlight
    ├── completion.rs             # Context-aware completion
    ├── menu.rs                   # Keyboard-driven interactive selection
    └── progress.rs               # Operation events and progress rendering
```

Keep orchestration in `console.rs`. The layout illustrates responsibilities. Combine them where existing modules already provide a clear boundary.

### 5.2 Component relationships

```mermaid
flowchart TD
    A[sentraup REPL] --> B[Console Orchestrator]
    B --> C[Terminal Capabilities]
    C --> D[Theme and Renderer]
    B --> E[Command Registry]
    E --> F[Help Renderer]
    E --> G[Completion and Prompt]
    B --> H[Interactive Menu]
    B --> I[Existing clap Parser]
    I --> J[Existing Dispatch and Native Execution]
    J --> K[Acquire / Package / systemd]
    K --> L[Operation Events]
    L --> D
    D --> M[TTY or Plain Output]
    F --> D
    H --> D
```

### 5.3 Design principles

- Keep business logic independent of ANSI styling, cursor control and terminal capabilities.
- Call the existing executor from the UI. Reuse the existing installation and service management code.
- Combine `clap` metadata with console-only commands in the registry.
- Sanitize untrusted user and remote text before passing it to the renderer.
- Emit events for observability. The operation itself determines its outcome.
- Preserve existing `anyhow` context and exit codes.

---

## 6. Implementation contracts

The following Rust interfaces are proposed starting points. Adapt ownership, lifetimes and error handling to the existing code. The snippets illustrate contracts and were not compiled as part of the original design.

### 6.1 Terminal capabilities (`capabilities.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Plain,
    Ansi16,
    Ansi256,
    TrueColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureMode {
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy)]
pub struct TerminalCapabilities {
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub color: ColorMode,
    pub hyperlinks: bool,
    pub cursor_control: bool,
    pub unicode: bool,
    pub width: usize,
}
```

Detect capabilities in this order.

1. Check `IsTerminal` separately on stdin, stdout and, where relevant, stderr.
2. Disable cursor movement and interactive selection on non-TTY streams or with `TERM=dumb`.
3. Honor `NO_COLOR`. In plain or non-TTY mode, disable OSC and other visual controls.
4. Detect color support conservatively from `COLORTERM=truecolor/24bit`, `TERM` and terminal metadata.
5. Detect OSC 8 from reliable terminal indicators. `TERM=xterm-256color` alone is insufficient. Fall back to plain URLs when support over SSH, tmux or screen is uncertain.
6. Read terminal width from Rustyline dimensions or an equivalent safe mechanism. Use 80 columns if unavailable.
7. After resizing, update dimensions on the next render.

Check for conflicts with existing CLI flags before adding these suggested console-only settings.

```text
SENTRAUP_COLOR=auto|always|never
SENTRAUP_HYPERLINKS=auto|always|never
SENTRAUP_BANNER=default|compact|rotate
SENTRAUP_UNICODE=auto|always|never
```

These names are proposals. Give `NO_COLOR`, non-TTY streams and `TERM=dumb` precedence. `always` can override capability detection on an interactive terminal. Document the scope and precedence of the settings in the README.

### 6.2 Central theme (`theme.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleRole {
    Brand,
    Primary,
    Secondary,
    Accent,
    Border,
    Command,
    Engine,
    Flag,
    Hint,
    Success,
    Warning,
    Error,
}
```

`Theme::paint(role, text)` replaces the existing `paint(text, style, enabled)` with named roles. UI modules should use roles instead of raw SGR. Reset style at the end of each span and return only text in plain mode. Mark unknown commands with the warning or error role. Use accent or secondary styles for engines and flags. Keep the meaning clear through text in ANSI fallback mode.

### 6.3 OSC 8 hyperlinks (`hyperlink.rs`)

Use the following fixed project links.

| Label | Target |
|---|---|
| GitHub | `https://github.com/Open-Sentra` |
| Documentation | `https://github.com/Open-Sentra/sentra-up/blob/main/docs/ARCHITECTURE.md` |
| Releases | `https://github.com/Open-Sentra/sentra-up/releases` |
| License | `https://github.com/Open-Sentra/sentra-up/blob/main/LICENSE` |

The OSC 8 sequence is `ESC ] 8 ; ; URL ESC \ LABEL ESC ] 8 ; ; ESC \`.

```rust
pub fn hyperlink(label: &str, url: &str, enabled: bool) -> String {
    // Accept only previously validated, fixed HTTPS addresses and labels.
    let valid = url.starts_with("https://")
        && !url.chars().any(char::is_control)
        && !label.chars().any(char::is_control);

    if !valid {
        return "[invalid link]".to_owned();
    }
    if !enabled {
        return format!("{label} ({url})");
    }
    format!("\x1b]8;;{url}\x1b\\{label}\x1b]8;;\x1b\\")
}
```

Generate opening and closing hyperlink sequences in the same span. In the first version, allow only the listed project HTTPS URLs. Do not generate links from user input or release metadata. The example’s scheme check is limited to predefined links.

Leave click handling to the terminal emulator. Depending on its settings the user may need Ctrl+click. Without hyperlink support, show a readable, copyable URL. Put URLs on separate lines on narrow screens. Preserve `github` and `github --url`. Opening the REPL must not launch a browser.

### 6.4 Renderer (`renderer.rs`)

Suggested components include `render_header`, `render_links`, `render_section`, `render_workspace`, `render_table`, `render_status` and `render_footer`.

Select the layout by terminal width.

| Width | Layout |
|---|---|
| ≥ 100 columns | Full header with inline metadata and links |
| 70–99 columns | Standard table and up to two lines of links |
| 40–69 columns | Compact banner, single-column engine list and one action per line |
| < 40 columns | Plain text, short header and minimal separators |

Measure the display width of unstyled text before applying styles. Byte length and ANSI-decorated strings give incorrect alignment. With Unicode disabled, use `>` for `›`, `-` for `─` and ASCII alternatives for arrows. Safely shorten or wrap externally supplied paths and errors and provide access to the full value when needed.

### 6.5 Command registry and help (`registry.rs`, `help.rs`)

```rust
pub enum CommandCategory {
    Acquisition,
    PackageManagement,
    SystemManagement,
    Console,
    Other,
}
```

- Use `Cli::command()` as the primary command metadata source.
- Use `get_subcommands()` for visible command names, descriptions, aliases and arguments.
- Register console commands such as `clear`, `exit`, `quit`, `version` and `help` where needed and deduplicate entries.
- Read categories from parser metadata or a small category map. Reuse descriptions and flags from the parser.
- Put uncategorized commands in `Other` or explicitly filter out entries that do not belong in the console.
- Exclude paths such as `Console` and `Serve` that `eval()` blocks inside the REPL from executable suggestions.
- Use existing detailed `clap` help for `help <command>`. Give a clear error for an unknown command.

### 6.6 Contextual completion (`completion.rs`, `prompt.rs`)

Retain `rustyline`. Split the existing `Syntax` helper’s responsibilities as needed to extend `Completer`, `Hinter`, `Highlighter` and `Validator`.

| Input | Expected suggestion |
|---|---|
| `ge` | `get` |
| `get phy` | `physics` |
| `get physics --fr` | `--from` |
| `get physics --from re` | `release` |
| `status ca` | `cartograph` |
| `help ins` | Valid matches such as `inspect`, `install` and `install-policy` |
| `install /path/to/pa` | Local package path completion where supported |

Read engine names from `catalog` and commands, flags and enum values from `clap` metadata where available. Suggest `all` only for commands that accept it. Resolve argument context from the tokens and cursor position.

Complete input in the following order.

1. Tokenize the text before the cursor using shell quoting and escaping rules, allowing an unfinished token.
2. Resolve the command, positional argument, flag or expected flag value.
3. Generate candidates from current command and engine metadata.
4. Filter by prefix, deduplicate and sort deterministically.
5. Calculate a UTF-8-safe replacement range for `rustyline` and preserve text after the cursor.
6. Complete a unique match or list multiple matches.

Preserve Rustyline history and Ctrl+R reverse search where supported. Fuzzy history suggestions can be considered separately if the library supports them. Keep history in memory by default and exclude tokens, passwords and secret arguments from suggestions and logs.

Validate completed input. A partially typed command should not be treated as a definitive failure. Use the existing `clap` and `eval()` path for final validation and dispatch. Completion never executes a command.

### 6.7 Menu integration (`menu.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcquisitionChoice {
    Release,
    Source,
    Continue,
    Cancel,
}
```

| Key | Action |
|---|---|
| Up / Down | Change selection |
| Enter | Confirm the selected action |
| Esc | Exit the menu and return to the REPL |
| Ctrl+C | Cancel and return before starting an operation |
| 1 / 2 | Preserve the numeric shortcuts in the menu and at startup |

Rustyline and the menu must take turns owning terminal raw mode. Release the readline loop before entering the menu and restore terminal state on return. Use an RAII guard to restore cursor visibility, styling and raw mode on errors or cancellation. An uncatchable signal such as `SIGKILL` prevents cleanup.

Translate choices into the existing `get --from release` and `get --from source` paths. Preserve authorization and confirmation for installation, policy and service changes. On non-TTY input, retain the existing plain-text interaction without screen redraws.

### 6.8 Operation states and progress (`progress.rs`)

```rust
pub enum OperationState {
    Pending,
    Running,
    Success,
    Warning,
    Failed,
    Skipped,
}

pub struct OperationEvent {
    pub operation: String,
    pub stage: String,
    pub state: OperationState,
    pub completed: Option<u64>,
    pub total: Option<u64>,
    pub message: Option<String>,
}
```

Map states to labels as follows: `Pending → [WAIT]`, `Running → [RUN ]`, `Success → [ OK ]`, `Warning → [WARN]`, `Failed → [FAIL]` and `Skipped → [SKIP]`.

- Acquisition, build, verification, installation and service workflows can emit events from their actual results. A small observer or callback adapter suffices initially.
- Show percentages only when reliable progress measurements exist. Skip the percentage for `total == 0` or `None`.
- With an unknown download size, show bytes received. For builds, show real stages or completed tasks when available. Avoid artificial percentages based on compiler logs.
- Preserve machine-consumed stdout, including package paths and JSON. Use an appropriate interactive stream for visual progress. Preserve stdout and stderr contracts for automation.
- Avoid concurrent redraws over child output. Suspend progress if necessary. Preserve privilege prompts, password input and child process I/O.
- Use existing logs or compatible line-based output on non-TTY streams. Omit spinner, cursor-up and carriage-return animation.

---

## 7. Dependency strategy

| Library | Status | Proposed use |
|---|---|---|
| `rustyline` | Existing | REPL, completion, hints, history and validation |
| `clap` | Existing | Command metadata and parsing |
| `anstyle` | Proposed | Central ANSI style model if existing facilities are insufficient |
| `unicode-width` | Proposed | Terminal display width measurement |
| `crossterm` | Optional | Keyboard events and controlled raw mode |
| `inquire` | Optional alternative | Ready-made selection menu as an alternative to a custom menu |
| `indicatif` | Optional | Progress based on real measurements |
| `comfy-table` | Optional | Tables if the existing renderer is insufficient |
| `ratatui` | Out of scope | Consider separately for a future TUI mode |

For any new dependency, check Rust 1.89 compatibility, GPL-3.0-only compatibility, required features and effects on `Cargo.lock`. Prefer existing Rustyline and ANSI facilities when sufficient. Avoid duplicate libraries serving the same purpose. Select and verify exact versions during implementation.

---

## 8. Security and backward compatibility

1. **Privilege boundary.** Preserve `eval()`, `native()` and existing sudo behavior. Route menu actions through the same executor without automatic privilege escalation.
2. **Terminal injection.** Escape ESC, OSC and C0/C1 controls in remote release metadata, paths, Git output, errors and other untrusted data. Keep application-generated SGR/OSC separate from external text. External sequences must not become executable commands or links.
3. **Command injection.** Map choices to fixed commands and argument values. Keep `shell_words` and `clap` parsing and avoid executing concatenated shell commands.
4. **Secrets.** Keep GitHub tokens, passwords, private keys, configuration contents and credentials out of progress and hints. Review existing history handling for secret exposure.
5. **Confirmation.** Retain existing release fallback, build and installation confirmations. Avoid new prompts that unexpectedly block automation.
6. **Terminal state.** Restore raw mode, cursor and style after menu exit, Ctrl+C or an error.
7. **Compatibility.** Preserve noninteractive `sentra-up` commands, the `sentraup` alias, the systemd `serve` flow, exit codes and package output paths.
8. **Clear semantics.** Keep `clear` behavior for the screen, supported scrollback, history and a fresh session. Preserve the user’s scrollback on normal startup.

---

## 9. Implementation stages

| Sprint | Work | Deliverable |
|---|---|---|
| S0 — Baseline | Inspect current sources, run tests, capture TTY and non-TTY fixtures and identify risks | Baseline behavior and test report |
| S1 — Foundation | Capabilities, semantic theme, width-aware rendering and plain fallback | Shared rendering layer |
| S2 — Branding and navigation | Fixed and compact banners, workspace table, OSC 8 and runtime version | Welcome screen |
| S3 — Help and registry | Clap integration, categories and detailed help | Dynamic command reference |
| S4 — Prompt | Token-aware completion, engine/flag/value suggestions, hints, highlighting and validation | Enhanced REPL |
| S5 — Interactive menus | Selection widget, cancellation, terminal state management and existing dispatch adapter | Keyboard-driven menus |
| S6 — Operation feedback | Event adapter, real stages and progress, safe output handling | Consistent operation reporting |
| S7 — QA and documentation | TTY and non-TTY regression tests, injection checks, screenshots and README | Release candidate |

### Implementation order

```mermaid
flowchart LR
    S0[Baseline] --> S1[Theme and Renderer]
    S1 --> S2[Startup and Links]
    S1 --> S3[Command Registry]
    S3 --> S4[Autocomplete]
    S2 --> S5[Interactive Menu]
    S4 --> S5
    S1 --> S6[Operation Feedback]
    S5 --> S7[QA and Docs]
    S6 --> S7
```

Run the relevant tests after each sprint and record their outcomes. Resolve functional regressions introduced by the UI before accepting the next sprint for release.

---

## 10. Test plan

### 10.1 Unit tests

- `Theme::paint()` emits no escape bytes in plain mode and resets each colored span.
- OSC 8 opening and closing sequences are correct, plain fallback is readable and input containing control characters is rejected.
- Check renderer alignment at 120, 80, 60, 40 and 32 columns.
- Unicode and ANSI spans preserve display width calculations.
- Help includes visible CLI and REPL commands, deduplicates aliases and filters hidden commands.
- Test completion in the middle of a word, with UTF-8, quotes, trailing whitespace, flags, enums, unknown commands and engine arguments.
- Handle zero, unknown and inconsistent totals when calculating progress.

### 10.2 Integration and PTY test matrix

| ID | Scenario | Expected result |
|---|---|---|
| T01 | Standard TTY startup | Banner, workspace and prompt render |
| T02 | `NO_COLOR=1` | Readable text without ANSI colors |
| T03 | `TERM=dumb` | No cursor controls, OSC or animation |
| T04 | Piped or redirected stdin/stdout | Automation works without new escape codes or required prompts |
| T05 | Narrow terminal and resize | Compact layout with tables inside the available width |
| T06 | OSC 8 supported | Correct fixed HTTPS targets and closing sequences |
| T07 | OSC 8 unsupported | Plain URLs |
| T08 | Initial `1`, `2`, empty Enter and direct command | Existing acquisition and REPL behavior |
| T09 | `get physics --from release` | Existing dispatch, validation and confirmations |
| T10 | Esc / Ctrl+C in the menu | Return to the REPL without applying the action |
| T11 | Menu error or terminal resize | Normal terminal state on return |
| T12 | `clear`, `help get`, `exit`, `quit`, `version` | Compatible behavior |
| T13 | `github --url`, `license --full` | Existing output contract |
| T14 | Command requiring sudo | Existing authorization and password prompt work |
| T15 | Failed download or verification | Report `FAIL` and do not install |
| T16 | Machine-readable build output | Preserve stdout package path and exit code |
| T17 | Remote metadata with ESC, OSC or C1 | Treat external controls as data |
| T18 | SSH, tmux, light and dark terminals | Compatible color fallback and legible text |
| T19 | Existing systemd and native tests | All regression checks pass |

Extend `tests/console-tty.py`. Normalize variable paths, versions and timestamps in terminal fixtures or snapshots. Prevent rotating logos from making fixtures nondeterministic.

### 10.3 Verification commands

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

Run `tests/console.sh`, `tests/console-tty.py` and `tests/native.sh` in accordance with CI and the README. Read the current scripts for their arguments. Run tests that install files or apply policy only in an isolated Linux VM, container or suitable test fixture. Report regressions separately from pre-existing lint differences.

For manual checks, use GNOME Terminal, VS Code Integrated Terminal and an SSH session. PTY tests verify hyperlink sequences. Verify actual click handling separately in a supporting terminal emulator.

---

## 11. Acceptance criteria

- [ ] The welcome screen uses actual local engine source data.
- [ ] A monochrome ASCII wordmark, dynamic version and compact banner are available.
- [ ] A central semantic theme controls colors and all information remains readable without color.
- [ ] GitHub, Documentation, Releases and License support both OSC 8 and plain URLs.
- [ ] Categorized help uses parser metadata and the REPL registry and covers all valid commands.
- [ ] Contextual completion works for commands, engines, flags and supported enum values.
- [ ] Keyboard menus support cancellation and preserve the default REPL behavior.
- [ ] Status and progress reflect measured values and actual outcomes.
- [ ] Non-TTY, `NO_COLOR`, `TERM=dumb` and narrow terminals have safe output.
- [ ] Existing CLI and REPL commands, package formats, confirmations, privilege boundaries and automation output remain compatible.
- [ ] Terminal injection, quoting, state restoration and secret handling are tested.
- [ ] Test and lint results are reported. CI passes or exceptions attributable to the baseline are documented.
- [ ] The README documents terminal features and includes current screenshots.

---

## 12. Implementation instructions for Codex

Use this document as the implementation specification and work in the existing SentraUp repository.

1. Inspect current `main` sources and tests and compare the assumptions in this report with the code.
2. Add regression coverage for existing behavior, then make small, reviewable changes in sprint order.
3. Preserve the CLI parser, `dispatch`, `native`, acquisition code and systemd lifecycle logic. Connect the UI to the existing executor.
4. Use runtime values for versions, engine states, paths and progress. Static mockups are illustrative.
5. Reuse existing dependencies. For any new crate, record its purpose, compatible version and verification.
6. Gate interactive features on TTY capabilities. Provide plain fallback and terminal state cleanup.
7. Keep changes within scope. The product license, package schema, public CLI contract and security policies are outside the redesign.
8. Run formatting, lint, unit, PTY and native tests in an appropriate isolated environment. Report untested paths or remaining risks.
9. Summarize changed files, dependencies, test results, compatibility and any design deviations.
10. Require an explicit user request to publish a release, tag, push to a remote or install or apply policies on live systems.

### Expected deliverables

- A modular Rust console implementation that builds.
- Updated `Cargo.toml` and `Cargo.lock` if dependencies require changes.
- Extended unit, integration and PTY tests.
- An updated `README.md`, architecture documentation where appropriate and `docs/images/sentraup-console.png`.
- Test results and a backward compatibility report.

---

## 13. Design decisions and limitations

This report translates the proposed Enterprise Console design into implementation guidance. The fixed default ASCII logo, English example copy, Graphite and Steel Blue palette, console-only environment variables and module layout were design proposals at the time of writing. Align interface language and optional settings with project standards during implementation.

The original report reflected an earlier source review. At that point the proposed code had not been applied or compiled, and the terminal prototypes and new tests had not been run. Emulator and multiplexer support varies. Include the test plan in implementation and release verification.

**Objective.** Provide a secure, maintainable interactive terminal for operators in the OpenSentra ecosystem while preserving SentraUp’s standalone installation and lifecycle management.
