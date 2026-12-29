#!/usr/bin/env bash
# Repo hygiene guard: it fails when an instruction/design doc, a private key, or an
# environment file is tracked in git. It inspects the tracked tree of the current repo
# (git ls-files), which means that `git add`-ing a forbidden file makes it go red,
# while a clean tree stays green. The rule set is in / §11.5 and CLAUDE.md.
set -eo pipefail
shopt -s nocasematch # match forbidden names whatever their case

# Instruction/design docs that are never allowed to be committed (§11.5).
docs=" CLAUDE.md voice-brandbook.html instruction.md DISTRIBUTION.md"
# Marker of embedded private-key material (BRE; it matches SSH/TLS and PGP headers).
key_marker='-----BEGIN [A-Z ]*PRIVATE KEY'

# Fail closed: a security guard must not succeed just because it found nothing to list.
if ! tracked=$(git ls-files 2>/dev/null); then
  echo "Repo hygiene guard: unable to list tracked files (not a git repo?)." >&2
  exit 2
fi

violations=()

while IFS= read -r path; do
  [ -n "$path" ] || continue
  base=${path##*/}

  for d in $docs; do
    if [[ $base == "$d" ]]; then
      violations+=("instruction/design doc: $path")
    fi
  done

  case $base in
    .env | .env.*) violations+=("environment file: $path") ;;
  esac

  case $base in
    *.tauri.key) violations+=("updater signing key: $path") ;;
  esac

  # Scan contents for private keys; this guard's own sources are skipped, since they
  # have to write the marker out in full.
  case $path in
    scripts/hygiene-guard.sh | scripts/hygiene-guard.test.sh) ;;
    *)
      if [ -f "$path" ] && LC_ALL=C grep -Iq -e "$key_marker" -- "$path" 2>/dev/null; then
        violations+=("embedded private key: $path")
      fi
      ;;
  esac
done <<<"$tracked"

if [ "${#violations[@]}" -gt 0 ]; then
  echo "Repo hygiene guard failed — forbidden files tracked:" >&2
  printf '  - %s\n' "${violations[@]}" >&2
  exit 1
fi

echo "Repo hygiene guard passed: no forbidden files tracked."
