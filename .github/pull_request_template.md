## What this changes

<!-- One paragraph. What was wrong, what the fix relies on. -->

## Why

<!-- The user-visible consequence, or the defect this closes. -->

## Checks

- [ ] `swift build && swift test`
- [ ] `python3 -m pytest Tests -q`
- [ ] macOS/iOS changes: `swift build && swift test`, plus a recorded macOS and simulator build
      (the hosted macOS jobs are manual — see `.github/workflows/ci.yml`)
- [ ] `bash -n setup/install.sh`
- [ ] No credential, hostname or personal detail added to the tree
- [ ] `CHANGELOG.md` updated if a user would notice the change

## Screenshots (UI changes)

<!-- Before/after. Crop out your own bots, hostnames and chats. -->
