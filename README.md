# sgit

English | [日本語](README_JP.md)

A friendlier git CLI, for people who don't get along with TUIs like gitui.
When it finds something that looks like a secret (.env files, keys, token-shaped values), it stops instead of warning and carrying on.

## Install

Linux (x86_64/aarch64) and macOS (Intel/Apple Silicon). Installs to `~/.local/bin/sgit` and sets up your PATH (bash/zsh/fish).
If the release has `SHA256SUMS`, the checksum is verified (older releases don't have one, so a 404 there warns and continues; any other download failure aborts).

```bash
curl -fsSL https://raw.githubusercontent.com/rds9dev/sgit/main/install.sh | sh
```

Prefer to read it first:

```bash
curl -fsSL -o install.sh https://raw.githubusercontent.com/rds9dev/sgit/main/install.sh
sh install.sh
```

Pin a version with `sh install.sh v1.1.1`. Change the destination with `SGIT_INSTALL_DIR=/path/to/bin` (absolute paths only).

Debian/Ubuntu (x86_64/aarch64): download the `.deb` from the [Releases](https://github.com/rds9dev/sgit/releases) page (`sgit_<version>_amd64.deb` or `sgit_<version>_arm64.deb`), then:

```bash
sudo apt install ./sgit_*_amd64.deb
```

That installs to `/usr/bin/sgit`. apt won't update it automatically, so grab a newer `.deb` when you want to upgrade.

Windows (PowerShell; works from cmd too once installed):

```powershell
irm https://raw.githubusercontent.com/rds9dev/sgit/main/install.ps1 | iex
```

That installs to `%LOCALAPPDATA%\Programs\sgit` and adds it to your user PATH. Pin with `$env:SGIT_VERSION = "v1.1.1"` first.

On first use, sgit runs a short setup dialog (language, color, auto update), starting in English. Run it again any time with `sgit setup`; scripts/agents never see it (`--json`/`--yes`/non-terminal shells skip it, `SGIT_NO_SETUP=1` opts out).

## Usage

```bash
sgit go                 # add -> check -> commit -> push, interactively
sgit status             # current state
sgit add                # stage everything
sgit unstage            # unstage everything (files optional)
sgit commit -m "fix"    # commit
sgit push
sgit pull
sgit log                # history with commit ids
sgit log --oneline      # id + subject only
sgit log --graph        # branch graph
sgit stash              # list stashes
sgit stash push -m wip  # shelve changes (-u includes untracked)
sgit stash pop          # bring them back
sgit diff               # diff
sgit branch             # list branches
sgit branch feature     # switch (creating it if needed)
sgit branch switch feature   # switch to an existing branch
sgit branch create feature   # create and switch
sgit branch delete feature   # delete
sgit scan               # secret-check staged changes only
sgit scan --worktree    # check working-tree changes
sgit scan --history     # check the whole history
sgit scan HEAD~3..HEAD  # check a commit range
sgit hook install       # also check plain `git commit` / `git push`
sgit hook uninstall
sgit doctor             # diagnose environment and settings
sgit update             # update to the latest release (SHA256 verified)
sgit update --check     # only check whether a new version exists
sgit init               # create a GitHub repo (private by default)
sgit init --public      # create it public (asks first)
sgit init --push        # create and push (secret check before pushing)
sgit pr                 # list pull requests
sgit pr create          # create a pull request
sgit issue              # list issues
sgit setting lang ja    # display language: Japanese
sgit setting color auto # color: auto | always | never
sgit setting auto-update on  # auto update (checked in the background, once a day)
sgit setup              # first-run setup dialog
sgit completion zsh     # shell completions: bash|zsh|fish|powershell|cmd
sgit help push          # usage for one command
```

From scripts and AI agents, use `--yes` plus JSON:

```bash
sgit go --yes -m "fix bug" --json
sgit status --json
sgit scan --staged --json
```

Without `--yes`, operations that need confirmation (`go`, `init`) fail in non-interactive shells. `--json` alone never skips confirmation (and prompts never corrupt the JSON).
`init` shows the repository name (owner/name), visibility, gh account and target folder before creating anything. The `--public` confirmation defaults to No.
Error JSON carries a stable `error_code` and `command`. `blocked` is a boolean, true only when a secret stopped the operation.

Exit codes: 0 = success, 1 = failure (cancelled, git failure, conflicts), 2 = usage error / confirmation required, 3 = blocked by the secret check (including too large to scan), 4 = not a repository / gh not logged in / no remote.

`sgit hook install` adds `pre-commit` (checks staged changes), `commit-msg` (checks the commit message and author identity) and `pre-push` (checks exactly the range being pushed, plus both the local and remote branch/tag names). Hooks installed by anything else are never overwritten or deleted. `--no-verify` bypasses them, so treat this as accident prevention, not a final line of defence.

## What the secret check covers

- `commit` / `go` / `scan`: added lines and file names in staged changes, plus the commit message
- `push` / `go` / `init --push`: every unpushed commit, one by one (added lines, added file names, commit message, author identity), plus the branch name. A secret inside a file or folder name itself is blocked too. A secret deleted later still blocks if it remains in history. Tags are never pushed (even with `push.followTags` set)
- `pr create` / `issue create`: title and body
- `init`: repository name and description
- Push destinations are verified with `ls-remote`. With multiple push URLs, all of them are checked; if any destination branch is missing or disagrees with local remote-tracking, the whole history is scanned (so changing the origin URL or swapping pushurls never lets unscanned history out). If a destination cannot be verified, nothing is pushed. The push sends exactly the scanned commit SHA
- Binary files and files with a `-diff` attribute are inspected too. If a diff is too large to check completely, sgit stops on the safe side
- Committing the removal of a secret file is allowed
- `go` / `commit` / `push` stop with guidance while merge conflicts are unresolved
- Secret-shaped values are masked in output (errors, success messages, JSON). Only the human-readable `sgit diff` shows your own working tree as-is (JSON diffs are masked)

Pass `--allow-secrets` only to override the check deliberately. Even then a warning is printed and the JSON records `allow_secrets` and `secret_findings_bypassed` (how many findings were overridden).

## Detection limits

This is pattern matching, not magic.

- Random high-entropy strings (20+ chars, mixed case + digits, entropy >= 4.5 bits/char) are flagged even without a known prefix; hex digests, UUIDs and lockfile integrity hashes pass. Split secrets (concatenation like `"ghp_" + "xxxx"`) and encoded secrets (base64, hex, reversed, encrypted) are not detected
- Working-file checks in `go --dry-run` and `scan --worktree` cover up to 5MB per file; larger files stop the operation. Diff checks cover 10MB per diff and 32MB in total; beyond that, sgit stops
- UTF-16/32 files are decoded and checked when they have a BOM, or when the NUL distribution identifies them as UTF-16. A BOM that fails to decode blocks. Unidentifiable binary content is not guaranteed
- Already-pushed history is outside the normal push check (`scan --history` can look at it). A secret that was already pushed must be revoked/rotated, not just deleted
- False positives happen. Exclude them with a committed `.sgitignore` (`path:<glob>`, `kind:<kind>:<glob>`, `label:<glob>` for commit-message/branch-name findings; `*` stays in one path segment, `**` crosses). Only the staged/committed copy applies — rules are read from the index for commit checks and from the tip commit for push/history checks, so an untracked `.sgitignore` does nothing. `path:` rules match file paths only, never commit messages. Suppressions are counted and reported in output and JSON (`sgitignore_suppressed`), never silent; unreadable/too-large files cannot be suppressed. Or override once with `--allow-secrets` for things that are really safe

## Authentication

sgit holds no tokens. GitHub integration is delegated to the `gh` command after `gh auth login`.

## Configuration

`~/.config/sgit/config.toml` (or under `XDG_CONFIG_HOME` if it is an absolute path; `%APPDATA%\sgit\config.toml` on Windows):

```toml
lang = "en"
color = "auto"
auto_update = false
```

With `auto_update = true`, sgit checks for a new release in the background at most once a day and updates itself (checksum verified). Off by default.

## Build

```bash
cargo build --release
```

Releases are prebuilt for Linux x86_64/aarch64 (musl), macOS x86_64/aarch64 and Windows x86_64. No crate dependencies. `sgit update` picks the right asset for your OS/architecture.

## License

MIT
