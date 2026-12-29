#!/bin/sh
set -eu

repo="rds9dev/safe-git-push"
asset="sgit-x86_64-unknown-linux-musl.tar.gz"
bin_dir="${SGIT_INSTALL_DIR:-$HOME/.local/bin}"
version="${1:-${SGIT_VERSION:-latest}}"

case "$(uname -m)" in
  x86_64|amd64) ;;
  *)
    echo "ごめん、今のリリースはx86_64 Linux用だけです（このマシン: $(uname -m)）" >&2
    exit 1
    ;;
esac

if [ "$version" = "latest" ]; then
  url="https://github.com/$repo/releases/latest/download/$asset"
else
  case "$version" in
    v*) ;;
    *) version="v$version" ;;
  esac
  url="https://github.com/$repo/releases/download/$version/$asset"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "sgitをダウンロード中..."
if command -v curl >/dev/null 2>&1; then
  curl -fsSL "$url" -o "$tmp/$asset"
elif command -v wget >/dev/null 2>&1; then
  wget -q "$url" -O "$tmp/$asset"
else
  echo "curlかwgetが必要です" >&2
  exit 1
fi

tar -xzf "$tmp/$asset" -C "$tmp"
mkdir -p "$bin_dir"
cp "$tmp/sgit" "$bin_dir/sgit"
chmod 755 "$bin_dir/sgit"
echo "インストール先: $bin_dir/sgit"

case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *)
    case "${SHELL:-}" in
      */zsh) rc="$HOME/.zshrc" ;;
      */bash) rc="$HOME/.bashrc" ;;
      *) rc="" ;;
    esac
    if [ -n "$rc" ]; then
      if [ -f "$rc" ] && { grep -qF "$bin_dir" "$rc" || grep -qF '$HOME/.local/bin' "$rc"; }; then
        echo "PATHの設定は$rcに既にあります"
      else
        if [ "$bin_dir" = "$HOME/.local/bin" ]; then
          line='export PATH="$HOME/.local/bin:$PATH"'
        else
          line="export PATH=\"$bin_dir:\$PATH\""
        fi
        printf '\n# sgit\n%s\n' "$line" >> "$rc"
        echo "$rcにPATHを追加しました"
      fi
      echo "新しいターミナルを開くか、次を実行してください:"
      echo "  . $rc"
    else
      echo "$bin_dirをPATHに追加してください"
    fi
    ;;
esac

if "$bin_dir/sgit" --version >/dev/null 2>&1; then
  "$bin_dir/sgit" --version
else
  "$bin_dir/sgit" --help | head -n 1
fi

command -v git >/dev/null 2>&1 || echo "注意: gitが見つかりません。sgitを使うにはgitが必要です"
command -v gh >/dev/null 2>&1 || echo "注意: ghが見つかりません。GitHub連携（init/pr/issue）には gh auth login が必要です"
echo "完了。sgit go で始められます"
