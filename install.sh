#!/bin/sh
set -eu
REPO="${DEVBOARD_REPO:-https://github.com/mindtec-victorf/anyboard}"
APP="${DEVBOARD_INSTALL_DIR:-$HOME/.local/share/devboard}"
BIN="${DEVBOARD_BIN:-$HOME/.local/bin}"
RELEASES="${DEVBOARD_RELEASES:-https://github.com/mindtec-victorf/anyboard/releases/download}"

stop() { echo "devboard: $1; nothing was installed" >&2; exit 1; }

latest() {
  if command -v curl >/dev/null 2>&1; then url=$(curl -fsSL -o /dev/null -w '%{url_effective}' "$REPO/releases/latest" 2>/dev/null) || url=
  else url=$(wget -S --spider "$REPO/releases/latest" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tr -d '\r' | tail -n 1) || url=; fi
  case "$url" in
    */tag/v*) echo "${url##*/tag/}" ;;
    *) gh release view -R mindtec-victorf/anyboard --json tagName -q .tagName 2>/dev/null || : ;;
  esac
}

sums() {
  url="$RELEASES/v$V/SHA256SUMS"
  curl -fsSL "$url" 2>/dev/null || wget -qO- "$url" 2>/dev/null || gh release download "v$V" -R mindtec-victorf/anyboard -p SHA256SUMS -O - 2>/dev/null
}

pin() {
  { sed -e "s/^VERSION=.*/VERSION=$V/" -e 's/^\(SHA256_[a-z0-9_]*\)=.*/\1=/' "$1"; } > "$1.pin"
  echo "$SUMS" | while read -r sum file; do
    t="${file#devboard-$V-}"; t="${t%.exe}"; var="SHA256_$(echo "$t" | tr '-' '_')"
    case "$sum$var" in *[!A-Za-z0-9_]*) continue ;; esac
    sed "s/^$var=.*/$var=$sum/" "$1.pin" > "$1.pin2"; mv "$1.pin2" "$1.pin"
  done
  cat "$1.pin" > "$1"; rm -f "$1.pin"
}

if [ -n "${DEVBOARD_SRC:-}" ]; then
  mkdir -p "$(dirname "$APP")"; rm -rf "$APP"; ln -s "$DEVBOARD_SRC" "$APP"
else
  command -v git >/dev/null 2>&1 || stop "git is needed to download"
  V="${DEVBOARD_VERSION:-$(latest)}"; V="${V#v}"
  [ -n "$V" ] || stop "could not find the latest published version at $REPO/releases (set DEVBOARD_VERSION to choose one)"
  case "$V" in [0-9]*.[0-9]*.[0-9]*) ;; *) stop "'$V' is not a version" ;; esac
  case "$V" in *[!0-9A-Za-z.-]*) stop "'$V' is not a version" ;; esac
  SUMS=$(sums) || SUMS=
  case "$SUMS" in *"devboard-$V-"*) ;; *) stop "version $V is not published, or its SHA256SUMS could not be read" ;; esac
  if [ "$(uname -s)" = Darwin ] && [ -z "${DEVBOARD_BINARY:-}" ]; then
    case "$(uname -m)" in arm64|aarch64) mac=aarch64-apple-darwin ;; *) mac=x86_64-apple-darwin ;; esac
    if ! echo "$SUMS" | grep -q "devboard-$V-$mac\$"; then
      cat >&2 <<MAC
devboard: version $V has no ready binary for this Mac ($mac); nothing was installed. Build it, then run this installer again:
  cargo install --git https://github.com/mindtec-victorf/anyboard --tag v$V devboard
  export DEVBOARD_BINARY="\$HOME/.cargo/bin/devboard"
Put the last line in your shell profile too.
MAC
      exit 1
    fi
  fi
  if [ -L "$APP" ]; then rm -f "$APP"; fi
  if [ -d "$APP/.git" ]; then
    git -C "$APP" fetch -q --depth 1 "$REPO" "refs/tags/v$V" && git -C "$APP" checkout -qf FETCH_HEAD || stop "git could not download v$V"
  else
    if [ -e "$APP" ]; then stop "$APP exists and is not a devboard install; move it away and run this again"; fi
    mkdir -p "$(dirname "$APP")"
    git -c advice.detachedHead=false clone -q --depth 1 --branch "v$V" "$REPO" "$APP" || stop "git could not download v$V"
  fi
  pin "$APP/scripts/devboard"
fi

mkdir -p "$BIN"
chmod +x "$APP/scripts/devboard" 2>/dev/null || true
ln -sf "$APP/scripts/devboard" "$BIN/devboard"
ln -sf "$APP/scripts/devboard" "$BIN/anyboard"
"$BIN/devboard" version >/dev/null || { echo "devboard: could not install the devboard binary" >&2; exit 1; }
echo "devboard: CLI at $BIN/devboard and $BIN/anyboard ($("$BIN/devboard" version))"

for agent_home in "$HOME/.codex" "$HOME/.copilot"; do
  [ -d "$agent_home" ] || continue
  mkdir -p "$agent_home/skills"
  ln -sfn "$APP/skills/devboard" "$agent_home/skills/devboard"
  echo "devboard: skill linked into $agent_home/skills/devboard"
done
[ -d "$HOME/.codex" ] && "$BIN/devboard" setup-agent codex
[ -d "$HOME/.gemini" ] && "$BIN/devboard" setup-agent gemini

case ":$PATH:" in *":$BIN:"*) ;; *) echo "devboard: add $BIN to your PATH" ;; esac
echo "devboard: done. Per project: 'devboard setup-agent cursor|copilot|agents', then 'devboard init <id> --title ... --repo .'"
