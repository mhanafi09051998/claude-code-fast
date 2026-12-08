# Claude Code Fast

**`ccf`: an agentic coding CLI for the Claude API, written in Rust.** It's an unofficial take on the Claude Code workflow. It ships as one small native binary with no Node.js runtime, so it starts instantly.

> **Unofficial project.** It is not affiliated with, endorsed by, or supported by Anthropic. "Claude" and "Claude Code" are trademarks of Anthropic, PBC. The code was written from scratch and contains no Claude Code source.

```
$ ccf
* Claude Code Fast
  model claude-opus-5-5 · effort high · ~/projects/my-app

> fix the failing test in src/parser.rs
⏺ Grep(fn parse_header)
  ⎿ src/parser.rs
⏺ Read(src/parser.rs)
  ⎿      1	use std::str; (+212 lines)
⏺ Edit(src/parser.rs)
⏺ Bash(cargo test parser)
  ⎿ test result: ok. 14 passed; 0 failed
⏺ The header parser now ignores the trailing CRLF, and `cargo test parser` passes.
```

## Features

- **Agent loop.** Claude reads, searches, edits and runs commands in your repository until the task is done.
- **Built-in tools:** `Read`, `Write`, `Edit`, `Glob`, `Grep` (all `.gitignore`-aware), `Bash` (with timeout), `WebFetch` and `TodoWrite`. Server-side `web_search` is included too.
- **Speed:**
  - native binary
  - responses stream as they are generated, including tool inputs (`eager_input_streaming`)
  - read-only tool calls run in parallel
  - automatic prompt caching, so each loop iteration re-reads the history from cache
- **Permission prompts** before `Write`, `Edit`, `Bash` and `WebFetch`. You can answer *yes*, *always this session* or *no*, or pass `--allowed-tools` / `--dangerously-skip-permissions`.
- **Edit safety:** files must be read before they can be edited or overwritten. Edits must match exactly once (unless `replace_all` is set), and files with Windows CRLF line endings are handled.
- **Project memory:** reads `~/.claude/CLAUDE.md` and any `CLAUDE.md`, `CLAUDE.local.md` and `AGENTS.md` found from the filesystem root down to the working directory.
- **Sessions:** saved per project. Resume the last one with `ccf --continue`.
- **Print mode** for scripts and pipes: `git diff | ccf -p "review this diff"`.
- **Current API features:**
  - adaptive thinking, with a summarized view of the reasoning
  - effort levels
  - server-side refusal fallbacks (`fallbacks: "default"`)
  - thinking blocks passed back unchanged

## Install

From source (needs a recent stable Rust toolchain):

```sh
cargo install --git https://github.com/mhanafi09051998/claude-code-fast
```

Or clone and build:

```sh
git clone https://github.com/mhanafi09051998/claude-code-fast
cd claude-code-fast
cargo build --release   # binary at target/release/ccf
```

## Sign in

Either of these works:

```sh
ant auth login                      # browser sign-in with the Anthropic CLI
# or
export ANTHROPIC_API_KEY=sk-ant-... # an API key from platform.claude.com
```

`ccf` looks for credentials in this order: `ANTHROPIC_API_KEY`, then `ANTHROPIC_AUTH_TOKEN`, then the `ant auth login` profile. Set `ANTHROPIC_BASE_URL` to use a proxy or gateway.

## Usage

```sh
ccf                                   # interactive session
ccf "explain the build system"        # interactive, starting with a prompt
ccf -p "list the TODOs in src/"       # print mode: answer, then exit
cat error.log | ccf -p "why does this fail?"
ccf --continue                        # resume the last session in this directory
ccf -m claude-sonnet-5-5 -e medium    # pick model and effort
ccf -p "run the tests and fix failures" --allowed-tools Bash,Edit
```

| Option | Description |
|---|---|
| `-p, --print` | Run non-interactively and print the answer. Tools that need permission are denied unless allowed. |
| `-m, --model` | Model ID (default `claude-opus-5-5`, env `CCF_MODEL`) |
| `-e, --effort` | `low`, `medium`, `high` (default), `xhigh`, `max` (env `CCF_EFFORT`) |
| `-c, --continue` | Resume the most recent session in this directory |
| `--allowed-tools` | Tools to run without asking, e.g. `Bash,Edit,Write` |
| `--dangerously-skip-permissions` | Never ask. Only use this in a sandbox. |
| `--max-tokens` | Output cap per response (default 64000) |
| `--max-turns` | Agent iterations per prompt (default 200) |
| `--no-fallback` | Disable server-side refusal fallbacks |
| `--no-web-search` | Do not offer the server-side web search tool |

### Slash commands

| Command | Action |
|---|---|
| `/help` | Show commands |
| `/clear` | Start a new conversation |
| `/compact` | Replace the history with a summary to free up context |
| `/model [id]` | Show or switch the model |
| `/effort [level]` | Show or set the effort level |
| `/cost` | Token usage and estimated cost |
| `/todos` | Show the task list |
| `/init` | Write or update `CLAUDE.md` for the project |
| `/exit` | Quit (or press Ctrl+D) |

Press Ctrl+C to interrupt a running turn. End a line with `\` to keep typing on the next line.

### Shell

On Windows, the `Bash` tool uses Git Bash when it is installed and falls back to PowerShell otherwise. On macOS and Linux it uses `bash` (or `sh`). Set `CCF_SHELL` to the path of another bash-compatible shell to override this. Every command starts in the working directory.

## How it works

| File | Role |
|---|---|
| `src/agent.rs` | Agent loop: stream a response, run tools (read-only ones in parallel), send the results back, repeat |
| `src/api.rs` | Raw HTTP client for `POST /v1/messages`, with retries for 429, 5xx and network errors |
| `src/stream.rs` | SSE parser that rebuilds the content blocks (text, thinking with signatures, tool use, server tools) |
| `src/history.rs` | Repairs history after an interrupt and cleans up after a server-side fallback |
| `src/tools/` | Tool schemas, input validation and implementations |
| `src/prompt.rs` | System prompt, environment details and project memory files |
| `src/repl.rs` | Interactive prompt and slash commands |

## Development

```sh
cargo test     # unit tests for the tools, stream parser and history helpers
cargo clippy --all-targets
```

## License

MIT. See [LICENSE](LICENSE).
