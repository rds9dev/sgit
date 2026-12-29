#!/bin/sh
set -eu
umask 022

repo="rds9dev/sgit"
version="${1:-${SGIT_VERSION:-latest}}"
bin_dir="${SGIT_INSTALL_DIR:-${HOME:-}/.local/bin}"

# Linux / macOS, x86_64 / arm64. Windows uses install.ps1.
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64|Linux-amd64) asset="sgit-x86_64-unknown-linux-musl.tar.gz" ;;
  Linux-aarch64|Linux-arm64) asset="sgit-aarch64-unknown-linux-musl.tar.gz" ;;
  Darwin-x86_64) asset="sgit-x86_64-apple-darwin.tar.gz" ;;
  Darwin-arm64) asset="sgit-aarch64-apple-darwin.tar.gz" ;;
  *)
    echo "ごめん、このOS/アーキテクチャ向けのリリースはありません（このマシン: $(uname -s) $(uname -m)）" >&2
    echo "対応: Linux x86_64/aarch64、macOS x86_64/arm64。Windowsは install.ps1 を使ってください" >&2
    exit 1
    ;;
esac

# バージョンは vX.Y.Z 形式（プレリリース付き可）か latest のみ。
# URLにそのまま入るので、パスに使える文字はここで止める。
if [ "$version" != "latest" ]; then
  case "$version" in
    v*) ;;
    *) version="v$version" ;;
  esac
  core="${version#v}"
  case "$core" in
    *[!0-9A-Za-z.+-]*|*..*|.*|*.|*.-*|*-.*)
      echo "バージョンの形式が不正です: $version（例: v0.2.0）" >&2
      exit 1
      ;;
  esac
  base="${core%%-*}"
  # Exactly three numeric components: 1.2.3abc must not pass
  # just because a glob * would swallow the tail.
  case "$base" in
    *[!0-9.]*|.*|*.|*..*)
      echo "バージョンの形式が不正です: $version（例: v0.2.0）" >&2
      exit 1
      ;;
  esac
  case "$base" in
    [0-9]*.[0-9]*.[0-9]*)
      case "$base" in
        *.*.*.*)
          echo "バージョンの形式が不正です: $version（例: v0.2.0）" >&2
          exit 1
          ;;
      esac
      ;;
    *)
      echo "バージョンの形式が不正です: $version（例: v0.2.0）" >&2
      exit 1
      ;;
  esac
fi

# インストール先: 絶対パスのみ。rcファイルへ書くので、シェルで
# 意味を持つ文字が入っていたら止める。
case "$bin_dir" in
  /*) ;;
  *)
    echo "SGIT_INSTALL_DIR は絶対パスで指定してください: $bin_dir" >&2
    exit 1
    ;;
esac
case "$bin_dir" in
  *'"'*|*'$'*|*'`'*|*':'*|*"'"*|*'\'*|*'
'*)
    echo "SGIT_INSTALL_DIR に使えない文字が入っています: $bin_dir" >&2
    exit 1
    ;;
esac
case "/$bin_dir/" in
  */../*)
    echo "SGIT_INSTALL_DIR に .. は使えません: $bin_dir" >&2
    exit 1
    ;;
esac
bin_dir="${bin_dir%/}"
[ -n "$bin_dir" ] || bin_dir="/"

if [ "$version" = "latest" ]; then
  base_url="https://github.com/$repo/releases/latest/download"
else
  base_url="https://github.com/$repo/releases/download/$version"
fi

command -v curl >/dev/null 2>&1 || {
  echo "curlが必要です" >&2
  exit 1
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

download() {
  curl -fsSL --proto '=https' --proto-redir '=https' --tlsv1.2 \
    --connect-timeout 10 --max-time 180 "$1" -o "$2"
}

echo "sgitをダウンロード中..."
download "$base_url/$asset" "$tmp/$asset"

# チェックサム: あれば必ず照合し、不一致は中止。旧リリースには
# SHA256SUMS がない（404）ため、その場合だけ警告して続行する
# （GitHubへのHTTPS接続自体は検証済み。理由は SECURITY-FIXES.md）。
# 404以外の失敗（5xx・ネットワーク・TLS等）は「ない」とは言えない
# ので中止する。
checksum_status="$(curl -sSL --proto '=https' --proto-redir '=https' --tlsv1.2 \
  --connect-timeout 10 --max-time 60 \
  -o "$tmp/SHA256SUMS" -w '%{http_code}' "$base_url/SHA256SUMS" 2>/dev/null)" || checksum_status="000"
case "$checksum_status" in
  200) ;;
  404)
    echo "警告: SHA256SUMSが見つかりません（旧リリース）。チェックサム照合なしで続行します" >&2
    rm -f "$tmp/SHA256SUMS"
    ;;
  *)
    echo "SHA256SUMSの取得に失敗しました（HTTP $checksum_status）。中止します" >&2
    exit 1
    ;;
esac
if [ -f "$tmp/SHA256SUMS" ]; then
  expected="$(awk -v a="$asset" '$2 == a || $2 == "*" a {print $1}' "$tmp/SHA256SUMS" | head -n 1)"
  case "$expected" in
    *[!0-9a-f]*|'')
      echo "SHA256SUMSに $asset の行がありません。中止します" >&2
      exit 1
      ;;
  esac
  if [ "${#expected}" -ne 64 ]; then
    echo "SHA256SUMSの形式が不正です。中止します" >&2
    exit 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$tmp/$asset" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$tmp/$asset" | awk '{print $1}')"
  else
    echo "sha256sum がないのでチェックサムを照合できません。中止します" >&2
    exit 1
  fi
  if [ "$actual" != "$expected" ]; then
    echo "チェックサムが一致しません。中止します" >&2
    exit 1
  fi
  echo "チェックサムOK"
fi

# tarの中身は想定ファイルだけ。絶対パス・..・symlink等は展開前に止める。
members="$(tar -tzf "$tmp/$asset")"
printf '%s\n' "$members" | while IFS= read -r member; do
  case "$member" in
    sgit|./sgit|README.md|./README.md|README_JP.md|./README_JP.md|LICENSE|./LICENSE|.|./) ;;
    *)
      echo "想定外のファイルが入っています: $member" >&2
      exit 1
      ;;
  esac
done
tar -tvzf "$tmp/$asset" | while IFS= read -r line; do
  case "$line" in
    -*|d*) ;;
    *)
      echo "通常ファイル以外が入っています: $line" >&2
      exit 1
      ;;
  esac
done

mkdir -p "$tmp/extract"
tar -xzf "$tmp/$asset" -C "$tmp/extract"
[ -f "$tmp/extract/sgit" ] && [ ! -L "$tmp/extract/sgit" ] || {
  echo "アーカイブに sgit がありません" >&2
  exit 1
}

mkdir -p "$bin_dir"
if [ -L "$bin_dir/sgit" ]; then
  echo "$bin_dir/sgit はsymlinkです。上書きしません" >&2
  exit 1
fi
if [ -d "$bin_dir/sgit" ]; then
  echo "$bin_dir/sgit はディレクトリです" >&2
  exit 1
fi
# stagingは予測できない名前で作る（mktemp）。既存ファイルや
# symlinkを踏まない。
staging="$(mktemp "$bin_dir/.sgit.tmp.XXXXXX")"
trap 'rm -rf "$tmp"; rm -f "$staging"' EXIT INT TERM
cp "$tmp/extract/sgit" "$staging"
chmod 755 "$staging"
mv -f "$staging" "$bin_dir/sgit"
echo "インストール先: $bin_dir/sgit"

case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *)
    case "${SHELL:-}" in
      */zsh) rc="${HOME:-}/.zshrc" ;;
      */bash) rc="${HOME:-}/.bashrc" ;;
      */fish) rc="${HOME:-}/.config/fish/config.fish" ;;
      *) rc="" ;;
    esac
    if [ -n "$rc" ] && [ -n "${HOME:-}" ]; then
      # Skip only when this bin_dir is already on the rc PATH.
      # The $HOME/.local/bin spelling counts only for the
      # default install dir, not a custom SGIT_INSTALL_DIR.
      if [ -f "$rc" ] && { grep -qF "$bin_dir" "$rc" || { [ "$bin_dir" = "${HOME:-}/.local/bin" ] && { grep -qF '$HOME/.local/bin' "$rc" || grep -qF '${HOME}/.local/bin' "$rc"; }; }; }; then
        echo "PATHの設定は$rcに既にあります"
      else
        mkdir -p "$(dirname "$rc")"
        if [ "${SHELL##*/}" = "fish" ]; then
          line="fish_add_path '$bin_dir'"
        elif [ "$bin_dir" = "${HOME:-}/.local/bin" ]; then
          line='export PATH="$HOME/.local/bin:$PATH"'
        else
          line="export PATH='$bin_dir':\"\$PATH\""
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
echo "完了。まず sgit setup（初回は自動で始まります）、あとは sgit go で始められます"
