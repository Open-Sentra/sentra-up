#!/usr/bin/env bash
# Reuse the real Git/Cargo packages made by native.sh. Only GitHub transport is replaced.
set -euo pipefail
cli=$1
lab=$2
work="$lab/console"
mkdir -p "$work/bin" "$work/assets" "$work/image with space" "$work/raw-image" "$work/source-image"
export FIXTURE_ROOT="$lab/sources" ASSETS="$work/assets"
export PATH="$work/bin:$PATH" XDG_CACHE_HOME="$work/xdg-cache"
cat > "$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
if [[ $1 == auth ]]; then [[ ${PUBLIC_ONLY:-no} != yes ]]; exit; fi
if [[ $1 == repo && $2 == clone ]]; then
  [[ $3 == github.com/Open-Sentra/sentra-physics ]]
  exec git clone --quiet -- "$FIXTURE_ROOT/sentra-pyhsics" "$4"
fi
endpoint=${!#}
case "$endpoint" in
  repos/Open-Sentra/sentra-web/releases/latest) cat "$ASSETS/web.json" ;;
  repos/Open-Sentra/sentra-web/releases/assets/76) cat "$ASSETS/web-asset" ;;
  repos/Open-Sentra/sentra-tap/releases/latest) cat "$ASSETS/tap.json" ;;
  repos/Open-Sentra/sentra-tap/releases/assets/42) cat "$ASSETS/tap-asset" ;;
  repos/Open-Sentra/sentra-physics/releases/latest) cat "$ASSETS/physics.json" ;;
  repos/Open-Sentra/sentra-physics/releases/assets/9) cat "$ASSETS/sp-server" ;;
  repos/Open-Sentra/sentra-physics/commits/tags%2Fv1.2.3)
    jq -n --arg sha "$(git -C "$FIXTURE_ROOT/sentra-pyhsics" rev-parse HEAD)" '{sha:$sha}' ;;
  repos/Open-Sentra/sentra-physics/contents/*)
    path=${endpoint#*/contents/}
    sha=$(git -C "$FIXTURE_ROOT/sentra-pyhsics" rev-parse HEAD)
    [[ $path == *"?ref=$sha" ]]
    git -C "$FIXTURE_ROOT/sentra-pyhsics" show "$sha:${path%%\?*}" ;;
  *) exit 1 ;;
esac
GH
cat > "$work/bin/curl" <<'CURL'
#!/usr/bin/env bash
set -eu
url=${!#}
[[ $url == https://api.github.com/repos/Open-Sentra/* ]]
exec gh api "${url#https://api.github.com/}"
CURL
cat > "$work/bin/xdg-open" <<'OPEN'
#!/usr/bin/env bash
set -eu
test "$1" = https://github.com/Open-Sentra
echo 'organization opened'
OPEN
chmod +x "$work/bin/"*
meta() {
  jq -n --arg name "$2" --arg digest "sha256:$(sha256sum "$1" | cut -d' ' -f1)" \
    --argjson id "$3" --argjson size "$(stat -c %s "$1")" \
    '{tag_name:"v1.2.3",assets:[{id:$id,name:$name,size:$size,digest:$digest}]}'
}
tap=$(find "$lab/output/releases" -type d -maxdepth 1 -name 'tap-*')
physics=$(find "$lab/output/releases" -type d -maxdepth 1 -name 'physics-*')
packed=$("$cli" pack "$tap" --output "$ASSETS")
archive_name=$(basename "$packed")
cp "$packed" "$ASSETS/tap-asset"
meta "$ASSETS/tap-asset" "$archive_name" 42 > "$ASSETS/tap.json"
cp "$physics/sentra-physics/target/release/sp-server" "$ASSETS/sp-server"
meta "$ASSETS/sp-server" sp-server 9 > "$ASSETS/physics.json"

"$cli" setup --root "$work/image with space"
alias_path="$work/image with space/usr/local/bin/sentraup"
test "$(readlink "$alias_path")" = sentra-up
printf 'old test executable' > "$work/image with space/usr/local/bin/sentra-up"
if "$cli" setup --root "$work/image with space"; then exit 1; fi
"$cli" setup --upgrade --root "$work/image with space"
cmp "$cli" "$alias_path"
cmd=("$alias_path" --source-root "$work/checkouts" --output-root "$work/cache")
printf 'help\nhelp get\ngithub\nlicense --full\nrun "%s"\nversion\nexit\n' "$tap" | NO_COLOR=1 "${cmd[@]}" > "$work/session"
grep -Fq 'MISSING' "$work/session"
grep -Fq 'organization opened' "$work/session"
grep -Fq 'GNU GENERAL PUBLIC LICENSE' "$work/session"
grep -Fxq 'fixture' "$work/session"
grep -Fq 'sentra-up ' "$work/session"
if LC_ALL=C grep -Fq $'\033' "$work/session"; then exit 1; fi

# Presentation overrides cannot inject terminal controls into redirected output.
printf 'help get\nhelp\n\nquit\n' | SENTRAUP_COLOR=always SENTRAUP_HYPERLINKS=always \
  "${cmd[@]}" > "$work/plain"
grep -Fq -- '--from' "$work/plain"
grep -Fq 'https://github.com/Open-Sentra/sentra-up/releases' "$work/plain"
grep -Fq 'open web' "$work/plain"
if LC_ALL=C grep -Fq $'\033' "$work/plain"; then exit 1; fi
# Each five-session cycle uses every logo, even when starting another process.
rotation="$work/rotation"
for launch in {1..10}; do
  SENTRAUP_BANNER=rotate XDG_CACHE_HOME="$rotation" "${cmd[@]}" console </dev/null > "$work/opening"
  sed '/^OpenSentra/,$d' "$work/opening" | sha256sum >> "$work/logos"
done
test "$(head -5 "$work/logos" | sort -u | wc -l)" -eq 5
test "$(tail -5 "$work/logos" | sort -u | wc -l)" -eq 5
test "$(sort -u "$work/logos" | wc -l)" -eq 5
test "$(sed -n '5p' "$work/logos")" != "$(sed -n '6p' "$work/logos")"

printf 'help clear\nclear\n2\nn\nversion\nexit\n' | "$alias_path" --source-root "$FIXTURE_ROOT" > "$work/reset"
grep -Fq 'Clear the screen and command history' "$work/reset"
grep -Fq 'The source repositories are ready' "$work/reset"
grep -Eq 'sentra-up [0-9.]+$' "$work/reset"
test "$(grep -c '^OpenSentra' "$work/reset")" -eq 2
if LC_ALL=C grep -Fq $'\033' "$work/reset"; then exit 1; fi

python3 "$(dirname "$0")/source-progress.py" "$alias_path"
python3 "$(dirname "$0")/console-tty.py" "$alias_path"

printf '2\nn\nexit\n' | "$alias_path" --source-root "$FIXTURE_ROOT" > "$work/welcome-source"
grep -Fq 'The source repositories are ready' "$work/welcome-source"
printf '1\nn\nn\nexit\n' | "${cmd[@]}" > "$work/welcome-release"
grep -Fq 'Verified' "$work/welcome-release"

# The IDE consumes this command without a TTY. Only its JSON result belongs on stdout.
SENTRAUP_CLIENT=vscode "${cmd[@]}" prepare tap --from release </dev/null |
  jq -e '.artifact_verified and .component=="tap" and (.path|startswith("/"))' >/dev/null
if "${cmd[@]}" prepare cartograph --from release </dev/null; then exit 1; else test "$?" -eq 3; fi
web_pkg=$(awk '/\/web-[a-f0-9]+$/ {print; exit}' "$lab/packages")
web_archive=$("$cli" pack "$web_pkg" --output "$ASSETS")
cp "$web_archive" "$ASSETS/web-asset"
meta "$ASSETS/web-asset" "$(basename "$web_archive")" 76 > "$ASSETS/web.json"
"${cmd[@]}" prepare web --from release | jq -e '.artifact_verified and .component=="web"' >/dev/null
printf 'get tap --from release --root "%s"\ny\n\nexit\n' "$work/image with space" | PUBLIC_ONLY=yes "${cmd[@]}" > "$work/archive-run"
test -f "$work/image with space/var/lib/sentra-up/tap.json"
printf 'y\n\n' | "${cmd[@]}" get physics --from release --root "$work/raw-image"
test -x "$work/raw-image/opt/sentra/bin/sp-server"
import=$(find "$work/cache/releases" -maxdepth 1 -type d -name 'physics-*')
"$cli" verify "$import"
jq -e '.kind=="sentra-up-github-release" and .tag=="v1.2.3"' "$import/release-record.json" >/dev/null
"$cli" export-v2 "$import" --output "$work/import-v2" --key-id test-community >/dev/null

python3 "$(dirname "$0")/web.py" "$cli" "$lab"

mv "$ASSETS/physics.json" "$ASSETS/unavailable.json"
printf 'y\ny\n1.2.3\ny\n\n' | "${cmd[@]}" get physics --from release --root "$work/source-image"
test -d "$work/checkouts/sentra-physics/.git"
test -f "$work/source-image/var/lib/sentra-up/physics.json"
printf 'y\n1.2.3\nn\n' | "${cmd[@]}" get physics --from source > "$work/cached-source" 2>&1
grep -Fq '==> Physics ready' "$work/cached-source"
if grep -Fq 'Compiling' "$work/cached-source" || LC_ALL=C grep -Fq $'\033' "$work/cached-source"; then exit 1; fi
printf 'dirty checkout\n' >> "$work/checkouts/sentra-physics/Cargo.toml"
if printf 'y\n1.2.3\n' | "${cmd[@]}" get physics --from source; then exit 1; fi
grep -Fq 'dirty checkout' "$work/checkouts/sentra-physics/Cargo.toml"

printf 'bad bytes' > "$ASSETS/tap-asset"
# Corrupt downloads must fail verification without offering a source fallback.
if "${cmd[@]}" prepare tap --from release </dev/null; then exit 1; else test "$?" -eq 1; fi
if "${cmd[@]}" get tap --from release --root "$work/raw-image" </dev/null; then exit 1; fi
# A link in an archive with a matching transport digest must still be rejected.
mkdir -p "$work/links/$(basename "$tap")"
ln -s "$work/must-not-exist" "$work/links/$(basename "$tap")/plan.json"
tar -czf "$ASSETS/tap-asset" -C "$work/links" "$(basename "$tap")"
meta "$ASSETS/tap-asset" "$archive_name" 42 > "$ASSETS/tap.json"
if "${cmd[@]}" get tap --from release --root "$work/raw-image" </dev/null; then exit 1; fi
test ! -e "$work/must-not-exist"
test ! -e "$work/raw-image/var/lib/sentra-up/tap.json"
