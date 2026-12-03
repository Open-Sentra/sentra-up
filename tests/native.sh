#!/usr/bin/env bash
# Exercise the public CLI offline. Each fixture has a real Git commit and Cargo binary.
set -euo pipefail
cli=$(realpath "${1:?path to native binary}")
lab=$(mktemp -d)
export XDG_STATE_HOME="$lab/state"
trap 'rm -rf -- "$lab"' EXIT
mkdir "$lab/sources" "$lab/output" "$lab/image" "$lab/prefix"
"$cli" plan > "$lab/plan"
for component in control-plane cartograph physics tap web; do
  row=$(jq -c --arg id "$component" '.[]|select(.id==$id)' "$lab/plan")
  repo="$lab/sources/$(jq -r .repo <<<"$row")"
  bin=$(jq -r .binary <<<"$row")
  if [[ $component == web ]]; then
    mkdir -p "$repo/backend/bin"
    echo '{}' > "$repo/backend/composer.lock"
    printf '#!/bin/sh\necho fixture\n' > "$repo/backend/bin/stack"
    cp "$(dirname "$0")/fixture-images.py" "$repo/backend/bin/build-images"
    chmod 0755 "$repo/backend/bin/"*
    while read -r asset; do
      mkdir -p "$(dirname "$repo/$asset")"
      echo "$asset" > "$repo/$asset"
    done < <(jq -r '.package_assets[].src|select(startswith("target/")|not)' <<<"$row")
    (cd "$repo"; git init -q; git add .; git -c user.name=CI -c user.email=test@example.invalid commit -qm fixture)
    continue
  fi
  mkdir -p "$repo/src"
  cat > "$repo/Cargo.toml" <<TOML
[package]
name="$(jq -r .package <<<"$row")"
version="0.1.0"
edition="2021"

[[bin]]
name="$bin"
path="src/main.rs"
TOML
  echo 'fn main() { println!("fixture"); }' > "$repo/src/main.rs"
  while read -r asset; do
    mkdir -p "$(dirname "$repo/$asset")"
    if [[ $asset == */10-loopback-policy.conf ]]; then
      printf '%s\n' '[Unit]' 'BindsTo=sentra-loopback-policy.service' 'After=sentra-loopback-policy.service' > "$repo/$asset"
    else
      echo "$asset" > "$repo/$asset"
    fi
  done < <(jq -r '.package_assets[].src' <<<"$row")
  if [[ $component == tap ]]; then
    printf '[capture]\ninterface = "fixture"\n' > "$repo/config/sentra-tap.local-afpacket.toml"
  fi
  if [[ $component == control-plane ]]; then
    cat > "$repo/src/main.rs" <<'RS'
fn main() {
    if std::env::args().nth(1).as_deref() == Some("serve") {
        loop { std::thread::park(); }
    }
    println!("fixture");
}
RS
    cat > "$repo/deploy/systemd/sentra-manager-api.service" <<'UNIT'
[Unit]
Description=Sentra Up disposable Manager fixture
[Service]
User=sentra-manager
ExecStart=/usr/local/bin/sentra-manager-api serve
[Install]
WantedBy=multi-user.target
UNIT
    echo 'uid = "REPLACE_WITH_HOST_UID"' > "$repo/config/templates/sentra-manager.local-cli.toml"
    echo '[Service]'  > "$repo/deploy/systemd/sentra-manager-api.local-cli.conf"
    echo '# test fixture' > "$repo/deploy/systemd/sentra-manager-cli.tmpfiles"
  fi
  (cd "$repo"; cargo generate-lockfile --offline; git init -q; git add .; git -c user.name=CI -c user.email=test@example.invalid commit -qm fixture)
done
cmd=("$cli" --source-root "$lab/sources" --output-root "$lab/output")
"${cmd[@]}" inspect all > /dev/null
# Redirected direct build keeps diagnostics on stderr and
# lists package paths on stdout; an uncached IDE prepare still returns JSON.
CARGO_NET_OFFLINE=true "${cmd[@]}" build all --version 0.1.0 > "$lab/packages" 2> "$lab/build.stderr" || {
  cat "$lab/build.stderr" >&2; exit 1
}
test "$(wc -l < "$lab/packages")" -eq 5
if [[ -n ${SENTRAUP_FIXTURE_ARCHIVE:-} ]]; then
  fixture=$(awk '/\/tap-[a-f0-9]+$/ {print; exit}' "$lab/packages")
  tar -czf "$SENTRAUP_FIXTURE_ARCHIVE" -C "$(dirname "$fixture")" "$(basename "$fixture")"
fi
grep -Fq 'building tap at ' "$lab/build.stderr"
CARGO_NET_OFFLINE=true SENTRAUP_CLIENT=vscode "$cli" --source-root "$lab/sources" --output-root "$lab/prepare-output" \
  prepare physics --from source --version 0.1.0 </dev/null 2> "$lab/prepare.stderr" |
  jq -e '.artifact_verified and .component=="physics"' >/dev/null || { cat "$lab/prepare.stderr" >&2; exit 1; }
grep -Fq 'building physics at ' "$lab/prepare.stderr"
"$cli" operations | jq -e 'any(.[]; .channel=="vscode" and .operation=="prepare" and .status=="done")' >/dev/null
"$cli" setup --root "$lab/image"
test -x "$lab/image/usr/local/bin/sentra-up"
test -f "$lab/image/etc/systemd/system/sentra-up.socket"
while read -r pkg; do
  "$cli" verify "$pkg"
  v2="$lab/$(basename "$pkg").v2"
  digest=$("$cli" export-v2 "$pkg" --output "$v2" --key-id local-test)
  test "$digest" = "$(sha256sum "$v2/manifest.json" | cut -d' ' -f1)"
  jq -e '.schema_version==2 and .channel=="development" and all(.components[]; .systemd.unit|endswith(".service"))' "$v2/manifest.json" >/dev/null
  (cd "$v2"; jq -r '.artifacts[] | "\(.sha256)  \(.path)"' manifest.json | sha256sum -c --quiet)
  if "$cli" export-v2 "$pkg" --output "$v2" --key-id local-test; then exit 1; fi
  installed=$("$cli" install "$pkg" --prefix "$lab/prefix")
  test "$("$cli" run "$installed")" = fixture
  "$cli" install "$pkg" --root "$lab/image"
  "$cli" install "$pkg" --root "$lab/image"
  unit=$(jq -r --arg id "$(jq -r .profile "$pkg/build-record.json")" '.[]|select(.id==$id)|.unit' "$lab/plan")
  test -f "$lab/image/etc/systemd/system/$unit"
done < "$lab/packages"
# A Cartograph Kafka readiness wait must not hold TAP or Physics at boot.
for unit in sentra-tap.service sentra-physics.service; do
  if grep -q 'sentra-cartograph.target' "$lab/image/etc/systemd/system/$unit.d/40-sentra-up-order.conf"; then exit 1; fi
done
"$(dirname "$0")/console.sh" "$cli" "$lab"
manager=$(head -1 "$lab/packages")
test "$("$cli" manager-config "$manager" --uid 1234)" = 'uid = 1234'
"$cli" install-policy "$manager" --root "$lab/image"
test -x "$lab/image/usr/local/libexec/sentra-loopback-policy"
if [[ ${2:-} == --disposable-systemd ]]; then
  # Intended only for a clean, dedicated VM.
  test ! -e /usr/local/bin/sentra-up
  test ! -e /usr/local/bin/sentra-manager-api
  echo '# fixture config' > "$lab/manager.toml"
  sudo "$cli" setup
  sudo /usr/local/bin/sentra-up install "$manager" --config "$lab/manager.toml"
  printf 'start control-plane\nstatus control-plane\nexit\n' | /usr/local/bin/sentraup > "$lab/live-console"
  grep -F 'start sentra-manager-api.service OK' "$lab/live-console"
  grep -F 'ActiveState=active' "$lab/live-console"
  sudo /usr/local/bin/sentra-up status control-plane | grep -F 'ActiveState=active'
  python3 "$(dirname "$0")/console-tty.py" /usr/local/bin/sentra-up --live-services
  sudo /usr/local/bin/sentra-up enable control-plane
  systemctl is-enabled sentra-manager-api.service
  env -u DISPLAY -u WAYLAND_DISPLAY python3 "$(dirname "$0")/web.py" /usr/local/bin/sentra-up "$lab" --live
  sudo /usr/local/bin/sentra-up stop control-plane
  sudo /usr/local/bin/sentra-up disable control-plane
  if systemctl is-active --quiet sentra-manager-api.service; then exit 1; fi
fi
tap=$(find "$lab/output/releases" -mindepth 1 -maxdepth 1 -type d -name 'tap-*')
test -f "$tap/sentra-tap/config/sentra-tap.local-afpacket.toml"
# Previously produced v1 releases remain usable from a portable prefix.
commit=$(jq -r '.sources[0].commit' "$tap/build-record.json")
legacy="$lab/tap-0-1-0-${commit:0:12}"
mkdir -p "$legacy/bin"
cp "$tap/sentra-tap/target/release/sentra-tap" "$legacy/bin/"
touch "$legacy/build.log"
echo '{"schema_version":1,"components":{"tap":{"directory":"sentra-tap","package":"sentra-tap","binary":"sentra-tap","features":["--no-default-features"]}}}' > "$legacy/recipes.json"
jq -n --arg id "$(basename "$legacy")" --arg commit "$commit" --arg recipe "$(sha256sum "$legacy/recipes.json" | cut -d' ' -f1)" \
  --arg sha "$(sha256sum "$legacy/bin/sentra-tap" | cut -d' ' -f1)" --argjson size "$(stat -c %s "$legacy/bin/sentra-tap")" \
  --arg lock "$(jq -r '.sources[0].locks["Cargo.lock"]' "$tap/build-record.json")" \
  '{schema_version:1,format:"sentra-up-community-v1",release_id:$id,version:"0.1.0",component:"tap",source_repository:"sentra-tap",source_commit:$commit,cargo_lock_sha256:$lock,recipe_sha256:$recipe,build_argv:["cargo","build","--locked","--release","-p","sentra-tap","--bin","sentra-tap","--no-default-features"],artifact:{path:"bin/sentra-tap",size_bytes:$size,sha256:$sha},production_accepted:false,sentractl_v2_installable:false}' > "$legacy/manifest.json"
mkdir -p "$lab/legacy-output/releases"
cp -r "$legacy" "$lab/legacy-output/releases/"
"$cli" --output-root "$lab/legacy-output" packages | jq -e '.[0] | .kind=="legacy" and .component=="tap" and .artifacts==1' >/dev/null
"$cli" verify "$legacy"
test "$("$cli" run "$legacy")" = fixture
if "$cli" install "$legacy" --root "$lab/image"; then exit 1; fi
remove=("$cli" --output-root "$lab/legacy-output" remove-package)
id=$(basename "$legacy")
if "${remove[@]}" --yes; then exit 1; fi
if "${remove[@]}" "../$id" --yes; then exit 1; fi
"${remove[@]}" "$id" --dry-run | grep -F 'Would remove'
printf '1\nn\n' | "${remove[@]}" | grep -F 'Removal cancelled'
test -d "$lab/legacy-output/releases/$id"
touch "$lab/legacy-output/releases/$id/unrelated"
if "${remove[@]}" "$id" --yes; then exit 1; fi
test -f "$lab/legacy-output/releases/$id/unrelated"
rm "$lab/legacy-output/releases/$id/unrelated"
printf '1\ny\n' | "${remove[@]}" | grep -F 'Removed prepared package'
test ! -e "$lab/legacy-output/releases/$id" && test -d "$legacy"
# Exercise mixed package formats alongside unrelated output and an external symlink.
bulk="$lab/bulk-output"
cp -r "$lab/output" "$bulk"
cp -r "$legacy" "$bulk/releases/"
mkdir "$bulk/releases/notes"
echo keep > "$bulk/releases/notes/file"
ln -s "$legacy" "$bulk/releases/link"
remove_all=("$cli" --output-root "$bulk" remove-package all)
"${remove_all[@]}" --dry-run > "$lab/preview"
test "$(grep -c '^Would remove prepared package ' "$lab/preview")" -eq 6
printf 'n\n' | "${remove_all[@]}" | grep -F 'Removal cancelled'
last="$bulk/releases/$(basename "$tap")"
touch "$last/unrelated"
if "${remove_all[@]}" --yes; then exit 1; fi
rm "$last/unrelated"
if flock -s "$last" "${remove_all[@]}" --yes; then exit 1; fi
python3 - "$cli" "$bulk" "$last" <<'PY'
import subprocess, sys
from pathlib import Path

cli, output, last = sys.argv[1:]
with subprocess.Popen([cli, "--output-root", output, "remove-package", "all"],
                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as proc:
    tail = b""
    while not tail.endswith(b"[y/N]"):
        byte = proc.stdout.read(1)
        assert byte, "removal exited before asking for confirmation"
        tail = (tail + byte)[-5:]
    added = Path(last) / "new-operator-file"
    added.write_text("keep")
    proc.communicate(b"y\n", timeout=20)
    assert proc.returncode != 0 and added.read_text() == "keep"
    added.unlink()
PY
"$cli" --output-root "$bulk" packages | jq -e 'length == 6' >/dev/null
printf 'y\n' | "${remove_all[@]}" > "$lab/removed"
test "$(grep -oF '[y/N]' "$lab/removed" | wc -l)" -eq 1
"$cli" --output-root "$bulk" packages | jq -e 'length == 0' >/dev/null
test -f "$bulk/releases/notes/file" && test -L "$bulk/releases/link" && test -d "$legacy"
"${remove_all[@]}" --yes | grep -F 'No prepared packages'
unit="$lab/image/etc/systemd/system/sentra-tap.service"
echo 'operator version' > "$unit"
if "$cli" install "$tap" --root "$lab/image"; then exit 1; fi
test "$(cat "$unit")" = 'operator version'
echo corrupt >> "$tap/sentra-tap/deployment/systemd/sentra-tap.service"
if "$cli" verify "$tap"; then exit 1; fi
echo dirty >> "$lab/sources/sentra-tap/src/main.rs"
if "${cmd[@]}" inspect tap; then exit 1; fi
