#!/usr/bin/env bash
# Shape-based credential scan. Deliberately dependency-free: CI must not need a marketplace action
# to notice a token in the tree.
#
# It looks for the *shape* of real credentials, not for words like "token" — tests legitimately
# contain canaries such as "gateway-token-do-not-leak", and a scanner that flags those teaches
# people to ignore it.
set -uo pipefail
cd "$(dirname "$0")/../.." || exit 2

fail=0
git rev-parse --git-dir >/dev/null 2>&1 || { echo "secret scan: not a git repository — refusing to report clean" >&2; exit 2; }

# A grep that rejects one of the options below exits 2, the pipeline's `|| true` swallows it and the
# scan would report clean about a tree it never read. (BusyBox rejected `--binary-files=without-match`
# exactly that way on an Alpine host.) Prove the options work before trusting silence.
printf '%s\n' 'sk-ant-0123456789abcdef' | grep -oE '\b(sk|rk)-[A-Za-z0-9_-]{20,}' >/dev/null 2>&1 \
  || { echo "secret scan: this grep cannot run -E -o — refusing to report clean" >&2; exit 2; }

# A canary is a credential-shaped string a test needs to prove redaction, or a placeholder a doc
# needs to show a shape. It is recognised by what it *spells*, never by where it sits: the marker
# lives inside the matched value (`sk-ant-0123456789abcdef`, `sk-proj-testcodexkey…`), and a real
# key is 40+ random characters that do not spell a word. The rule is applied per value, so a canary
# on one line never excuses a different value in the same file.
CANARY='canary|dummy|fake|example|placeholder|redact|sample|notreal|test|0123456789|1234567890|abcdefghijklmnop'

scan() {
  local name=$1 pattern=$2
  local hits line values real=""
  hits=$(git ls-files -z | xargs -0 grep -InE "$pattern" 2>/dev/null | grep -v '100\.64\.0\.1' || true)
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    values=$(printf '%s\n' "$line" | grep -oE "$pattern" || true)
    # No extractable value, or one that is not a canary: report the line.
    if [ -z "$values" ] || printf '%s\n' "$values" | grep -qvE "$CANARY"; then
      real+="$line"$'\n'
    fi
  done <<< "$hits"
  if [ -n "$real" ]; then
    echo "::error::$name"
    printf '%s' "$real" | cut -c1-200
    fail=1
  fi
}

scan "private key material"      '-----BEGIN (RSA |EC |OPENSSH |PGP )?PRIVATE KEY-----'
scan "OpenAI/Anthropic style key" '\b(sk|rk)-[A-Za-z0-9_-]{20,}'
scan "GitHub token"              '\bgh[pousr]_[A-Za-z0-9]{30,}'
scan "Slack token"               '\bxox[baprs]-[A-Za-z0-9-]{10,}'
scan "AWS access key id"         '\bAKIA[0-9A-Z]{16}\b'
scan "Google API key"            '\bAIza[0-9A-Za-z_-]{35}\b'
scan "JWT"                       '\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.'
scan "tailnet address"           '\b100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.[0-9]{1,3}\.[0-9]{1,3}\b'

# A tailnet DNS name is not a secret; it is however somebody's private network, and it names their
# installation — which is how one host's `…ts.net` ended up as a compiled-in default in the bridge.
# `example` and `tailnet` are the placeholders the tests and docs use, so they are the allowlist and
# everything else under two labels is treated as real.
tunnel=$(git ls-files -z | xargs -0 grep -InE \
           '[A-Za-z0-9-]+\.[A-Za-z0-9-]+\.ts\.net' 2>/dev/null \
         | grep -viE '\.(example|tailnet)\.ts\.net' || true)
if [ -n "$tunnel" ]; then
  echo "::error::tailnet hostname"
  printf '%s\n' "$tunnel" | cut -c1-200
  fail=1
fi

# File contents are only half of the surface. A fetched mirror was once committed under a path
# shaped like its URL, which leaked the tailnet host in the filename while every file's contents
# scanned clean. Scan the listing itself, and refuse tracked build artifacts.
tracked_paths=$(git ls-files | grep -E '[A-Za-z0-9-]+\.[A-Za-z0-9-]+\.ts\.net' | grep -viE '\.(example|tailnet)\.ts\.net' || true)
if [ -n "$tracked_paths" ]; then
  echo "::error::tailnet hostname in tracked path"
  printf '%s\n' "$tracked_paths" | cut -c1-200
  fail=1
fi
artifacts=$(git ls-files | grep -E '\.(ipa|dmg|zip)$' || true)
if [ -n "$artifacts" ]; then
  echo "::error::tracked build artifact"
  printf '%s\n' "$artifacts" | cut -c1-200
  fail=1
fi

# A tailnet address is not a secret; it is however somebody's private network, and this repo is
# published. Keep the check separate so the failure message can say which of the two it is.
printf 'secret scan: %s\n' "$([ $fail -eq 0 ] && echo clean || echo FAILED)"
exit $fail
