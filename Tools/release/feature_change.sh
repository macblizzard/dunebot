#!/usr/bin/env bash
# Land one feature change through the repository's own guards.
#
#   Tools/release/feature_change.sh \
#     --title "Live Activity: the card wears the Dunebot name" \
#     --version 0.1.789 --build 789 \
#     --files Apps/DuneLiveActivity/DuneTurnLiveActivity.swift Tools/release/feature_change.sh \
#     --notes "The Lock Screen card and its VoiceOver sentence now say Dunebot." \
#     --merge --dispatch
#
# What it does, in order:
#   * refuses to run on `main`/`master`, with unrelated dirty state, an in-progress merge/rebase, a
#     duplicate release tag, or no usable GitHub auth;
#   * stages exactly the files named with `--files`/`--file` (never a blanket add) and commits them
#     with exactly one `Co-authored-by: OpenBot` trailer;
#   * pushes the current branch without rewriting remote history, reuses its open PR or opens one
#     against `main`, waits for every reported PR check, and merges through GitHub's own protections;
#   * with `--dispatch`, verifies the PR is merged into `origin/main`, dispatches
#     `.github/workflows/ci.yml` from `main` with the supplied version/build, waits for the `Apps`
#     job, and prints the run id plus version/build/notes as a handoff for the release signer.
#
# It does not sign or publish, and it never reads or prints a signing key. The handoff is where
# this script stops: the release signer signs and publishes the unsigned CI artifacts.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

REPO=${REPO:-macblizzard/dunebot}
MAIN_BRANCH=${MAIN_BRANCH:-main}
WORKFLOW_FILE=".github/workflows/ci.yml"
WORKFLOW_NAME="$(basename "$WORKFLOW_FILE")"
TRAILER='Co-authored-by: OpenBot <335604065+openbotgit[bot]@users.noreply.github.com>'

CHECK_INTERVAL=${CHECK_INTERVAL:-10}
CHECK_TIMEOUT_SECONDS=${CHECK_TIMEOUT_SECONDS:-3600}
RUN_INTERVAL=${RUN_INTERVAL:-15}
RUN_TIMEOUT_SECONDS=${RUN_TIMEOUT_SECONDS:-3600}
DISPATCH_POLL_SECONDS=${DISPATCH_POLL_SECONDS:-5}
DISPATCH_WAIT_SECONDS=${DISPATCH_WAIT_SECONDS:-300}

TITLE=""
VERSION=""
BUILD=""
NOTES=""
NOTES_FILE=""
MERGE=0
RELEASE=0
HANDOFF=0
FILES=()

TMP_DIR=""

usage() {
    cat <<'EOF'
usage: Tools/release/feature_change.sh --title TITLE --version VERSION --build BUILD
                                      --files PATH [PATH ...]
                                      [--notes NOTES | --notes-file PATH]
                                      [--merge]
                                      [--dispatch | --release | --publish | --handoff]

Land one feature change through the repository's guards. The current branch is used; it must not
be main or master. Only the files named with --files/--file are staged.

Required:
  --title TITLE          Feature title (also the commit subject and PR title; --feature-title is
                          an alias)
  --version VERSION      Marketing version, without the tag's leading `v` (e.g. 0.1.789)
  --build BUILD          Build number the CI dispatch receives (e.g. 789)
  --files PATH ...       Files to commit, repository-relative. Later paths may follow until the
                          next option. `--file PATH` adds one file; commas also separate paths.

Options:
  --notes NOTES          Release notes for the handoff. If omitted, Tools/release/release_notes.py
                          supplies them, then a one-line fallback.
  --notes-file PATH      Read the notes from a file (mutually exclusive with --notes).
  --merge                Wait for PR checks and merge through GitHub's protections. Without this,
                          the helper stops with the PR open and says how to resume.
  --dispatch             Explicit release flag: after a merged PR, dispatch ci.yml from main with
                          --version/--build, wait for the Apps job, and print the signing publisher
                          handoff.
  --release              Alias for --dispatch.
  --publish              Explicit release flag with the handoff (alias of --dispatch; this helper
                          still does not sign or publish).
  --handoff              Alias of --dispatch/--publish.
  -h, --help             Show this help and exit.

The helper never bypasses branch protections and never rewrites a pushed branch. It does not create
release tags; it refuses a version whose tag already exists locally or on origin.
EOF
}

die() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

cleanup() {
    if [ -n "${TMP_DIR:-}" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
}

require_value() {
    [ "$#" -ge 2 ] && [ -n "${2:-}" ] || die "$1 needs a value"
}

add_file() {
    local raw=$1 path=$1

    while [ "${path#./}" != "$path" ]; do
        path=${path#./}
    done
    case "$path" in
        ''|.|..|/*|../*|*/../*|*/..)
            die "files must be repository-relative and must not climb out of the tree: $raw"
            ;;
    esac
    case "$path" in
        *$'\n'*|*$'\r'*)
            die "a file path contains a line break: $raw"
            ;;
    esac
    FILES+=("$path")
}

add_file_list() {
    local raw=$1 part
    local parts=()
    IFS=',' read -r -a parts <<< "$raw"
    for part in "${parts[@]}"; do
        [ -n "$part" ] || die "empty path in --files: $raw"
        add_file "$part"
    done
}

parse_args() {
    while [ "$#" -gt 0 ]; do
        case "$1" in
            -h|--help)
                usage
                exit 0
                ;;
            --title|--feature-title)
                require_value "$@"
                TITLE=$2
                shift 2
                ;;
            --title=*|--feature-title=*)
                TITLE=${1#*=}
                shift
                ;;
            --version)
                require_value "$@"
                VERSION=$2
                shift 2
                ;;
            --version=*)
                VERSION=${1#*=}
                shift
                ;;
            --build)
                require_value "$@"
                BUILD=$2
                shift 2
                ;;
            --build=*)
                BUILD=${1#*=}
                shift
                ;;
            --notes)
                require_value "$@"
                NOTES=$2
                shift 2
                ;;
            --notes=*)
                NOTES=${1#*=}
                shift
                ;;
            --notes-file)
                require_value "$@"
                NOTES_FILE=$2
                shift 2
                ;;
            --notes-file=*)
                NOTES_FILE=${1#*=}
                shift
                ;;
            --file)
                require_value "$@"
                add_file "$2"
                shift 2
                ;;
            --file=*)
                add_file "${1#*=}"
                shift
                ;;
            --files|--paths)
                local files_option=$1
                shift
                [ "$#" -gt 0 ] || die "$files_option needs at least one path"
                while [ "$#" -gt 0 ]; do
                    case "$1" in
                        --*) break ;;
                    esac
                    add_file_list "$1"
                    shift
                done
                ;;
            --files=*|--paths=*)
                add_file_list "${1#*=}"
                shift
                ;;
            --merge)
                MERGE=1
                shift
                ;;
            --dispatch|--release)
                RELEASE=1
                shift
                ;;
            --publish|--handoff)
                RELEASE=1
                HANDOFF=1
                shift
                ;;
            --)
                shift
                while [ "$#" -gt 0 ]; do
                    add_file_list "$1"
                    shift
                done
                ;;
            *)
                die "unknown option: $1 (try --help)"
                ;;
        esac
    done
}

validate_args() {
    [ -n "$TITLE" ] || die "--title is required"
    [ -n "$VERSION" ] || die "--version is required"
    [ -n "$BUILD" ] || die "--build is required"
    [ "${#FILES[@]}" -gt 0 ] || die "at least one --files/--file path is required"

    case "$TITLE" in
        *$'\n'*|*$'\r'*)
            die "--title must be one line (it is the commit subject)"
            ;;
    esac
    if printf '%s\n' "$TITLE" | grep -qi '^[[:space:]]*Co-authored-by:'; then
        die "--title must not contain the commit trailer; the helper adds exactly one"
    fi
    case "$VERSION" in
        v*)
            die "--version must not start with the tag's 'v' (use 0.1.789, not v0.1.789)"
            ;;
        *[!A-Za-z0-9._-]*|'')
            die "--version must contain only letters, digits, dots, underscores or dashes"
            ;;
    esac
    case "$BUILD" in
        *[!A-Za-z0-9._-]*|'')
            die "--build must contain only letters, digits, dots, underscores or dashes"
            ;;
    esac

    if [ -n "$NOTES" ] && [ -n "$NOTES_FILE" ]; then
        die "--notes and --notes-file are mutually exclusive"
    fi
    if [ -n "$NOTES_FILE" ]; then
        [ -r "$NOTES_FILE" ] || die "cannot read --notes-file: $NOTES_FILE"
        NOTES="$(cat -- "$NOTES_FILE")"
    fi
    if [ -z "$NOTES" ]; then
        NOTES="$(python3 "$ROOT/Tools/release/release_notes.py" 2>/dev/null || true)"
    fi
    [ -n "$NOTES" ] || NOTES="Feature change: $TITLE."

    if [ "$RELEASE" = 1 ] && [ "$MERGE" != 1 ]; then
        die "--dispatch/--release/--publish/--handoff requires --merge: a release starts only from a merged PR"
    fi
}

require_git() {
    git rev-parse --is-inside-work-tree >/dev/null 2>&1 || die "not inside a git work tree"
}

require_repo_tools() {
    command -v gh >/dev/null 2>&1 || die "GitHub CLI 'gh' is required"
    git remote get-url origin >/dev/null 2>&1 || die "an 'origin' remote is required"
}

assert_branch() {
    BRANCH="$(git symbolic-ref --quiet --short HEAD)" \
        || die "HEAD is detached; check out the feature branch you intend to land"

    case "$BRANCH" in
        main|master)
            die "refusing to run on $BRANCH; use a feature branch"
            ;;
    esac
}

assert_no_in_progress_operation() {
    local marker git_path

    for marker in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do
        if git rev-parse -q --verify "$marker" >/dev/null 2>&1; then
            die "a $marker operation is in progress; finish or abort it first"
        fi
    done
    for marker in rebase-merge rebase-apply; do
        git_path="$(git rev-parse --git-path "$marker")"
        [ ! -d "$git_path" ] || die "a rebase is in progress; finish or abort it first"
    done
    [ -z "$(git ls-files -u)" ] || die "the index has unmerged paths; resolve them first"
}

is_listed_path() {
    local candidate=$1 file

    for file in "${FILES[@]}"; do
        [ "$file" = "$candidate" ] && return 0
    done
    return 1
}

assert_only_listed_dirty() {
    local path

    while IFS= read -r -d '' path; do
        if ! is_listed_path "$path"; then
            die "refusing dirty unrelated state: '$path' is changed but not listed. Commit it, or add it with --files."
        fi
    done < <(
        git diff --cached --name-only -z
        git diff --name-only -z
        git ls-files --others --exclude-standard -z
    )
}

validate_files() {
    local file

    for file in "${FILES[@]}"; do
        if [ -e "$ROOT/$file" ] && [ ! -f "$ROOT/$file" ] && [ ! -L "$ROOT/$file" ]; then
            die "'$file' is a directory; name the files to stage instead"
        fi
        if ! git ls-files --error-unmatch -- "$file" >/dev/null 2>&1; then
            if [ ! -e "$ROOT/$file" ] && [ ! -L "$ROOT/$file" ]; then
                die "'$file' is neither tracked nor present in the tree"
            fi
        fi
    done
}

assert_tag_available() {
    local tag="v$VERSION" remote_tag

    if git show-ref --verify --quiet "refs/tags/$tag"; then
        die "release tag already exists locally: $tag"
    fi
    remote_tag="$(git ls-remote --tags --refs origin "refs/tags/$tag")" \
        || die "could not read release tags from origin"
    [ -z "$remote_tag" ] || die "release tag already exists on origin: $tag"
}

require_gh_auth() {
    local token

    if [ -z "${GH_CONFIG_DIR:-}" ] && [ "$(id -u)" = 0 ] && [ -r /root/.config/gh/hosts.yml ]; then
        export GH_CONFIG_DIR=/root/.config/gh
    fi

    if [ -n "${GH_TOKEN:-}" ]; then
        return
    fi
    if [ -n "${GITHUB_TOKEN:-}" ]; then
        export GH_TOKEN="$GITHUB_TOKEN"
        return
    fi
    if gh auth status >/dev/null 2>&1; then
        return
    fi
    if [ -r "${HOME:-}/.config/gh/hosts.yml" ]; then
        # The same fallback the publisher wrapper uses: `gh auth status` can report logged out while
        # hosts.yml holds a working token. The value is exported, never printed.
        token="$(python3 -c \
            "import pathlib,re,sys; m=re.search(r'oauth_token:\s*(\S+)', pathlib.Path(sys.argv[1]).read_text()); print(m.group(1) if m else '')" \
            "${HOME:-}/.config/gh/hosts.yml" 2>/dev/null || true)"
        if [ -n "$token" ]; then
            export GH_TOKEN="$token"
            return
        fi
    fi
    die "no GitHub auth: export GH_TOKEN/GITHUB_TOKEN or run 'gh auth login'"
}

stage_files() {
    local path

    git add -- "${FILES[@]}"
    while IFS= read -r -d '' path; do
        is_listed_path "$path" || die "staged a path that was not explicitly listed: $path"
    done < <(git diff --cached --name-only -z)
}

head_is_this_change() {
    local count

    [ "$(git log -1 --format=%s)" = "$TITLE" ] || return 1
    count="$(git log -1 --format=%B | grep -Fxc "$TRAILER" || true)"
    [ "$count" = 1 ]
}

commit_files() {
    local message="$TMP_DIR/commit-message" count

    if git diff --cached --quiet --; then
        if head_is_this_change; then
            echo "reusing the existing commit on $BRANCH"
            return
        fi
        die "no changes to commit in the listed files"
    fi

    {
        printf '%s\n\n' "$TITLE"
        printf '%s\n' "$TRAILER"
    } > "$message"

    git commit -F "$message"
    count="$(git log -1 --format=%B | grep -Fxc "$TRAILER" || true)"
    [ "$count" = 1 ] || die "the commit has $count OpenBot trailers; expected exactly one"
}

push_branch() {
    local remote_sha

    remote_sha="$(git ls-remote --heads origin "refs/heads/$BRANCH")" \
        || die "could not read the remote branch state for $BRANCH"
    if [ -n "$remote_sha" ]; then
        git fetch --no-tags origin "$BRANCH" >/dev/null \
            || die "could not fetch origin/$BRANCH"
        remote_sha="$(git rev-parse FETCH_HEAD)"
        git merge-base --is-ancestor "$remote_sha" HEAD \
            || die "origin/$BRANCH has commits not in this tree; refusing to rewrite the remote branch"
    fi

    git push --set-upstream origin "$BRANCH"
}

create_or_reuse_pr() {
    local rows count base url

    rows="$(gh pr list --repo "$REPO" --head "$BRANCH" --state open \
        --json number,baseRefName --jq '.[] | "\(.number)\t\(.baseRefName)"')" \
        || die "could not list pull requests for $BRANCH"

    if [ -n "$rows" ]; then
        count="$(printf '%s\n' "$rows" | wc -l | tr -d '[:space:]')"
        [ "$count" = 1 ] || die "more than one open PR targets $BRANCH; resolve that first"
        PR="${rows%%$'\t'*}"
        base="${rows#*$'\t'}"
        [ "$base" = "$MAIN_BRANCH" ] || die "existing PR #$PR targets '$base', not '$MAIN_BRANCH'"
        echo "reusing PR #$PR"
        return
    fi

    {
        printf 'Version: %s\n' "$VERSION"
        printf 'Build: %s\n\n' "$BUILD"
        printf '%s\n\n' "$NOTES"
        printf 'Created with Tools/release/feature_change.sh. Only explicitly listed files were staged.\n'
    } > "$TMP_DIR/pr-body"

    url="$(gh pr create --repo "$REPO" --base "$MAIN_BRANCH" --head "$BRANCH" \
        --title "$TITLE" --body-file "$TMP_DIR/pr-body")" \
        || die "could not create a pull request for $BRANCH"

    PR="${url##*/}"
    case "$PR" in
        ''|*[!0-9]*) die "could not read the new PR number from: $url" ;;
    esac
    echo "created PR #$PR"
}

wait_for_checks() {
    local pr=$1 total bad

    echo "waiting for PR #$pr checks (timeout ${CHECK_TIMEOUT_SECONDS}s)"
    if command -v timeout >/dev/null 2>&1; then
        if ! timeout "$CHECK_TIMEOUT_SECONDS" \
            gh pr checks "$pr" --repo "$REPO" --watch --interval "$CHECK_INTERVAL"; then
            gh pr checks "$pr" --repo "$REPO" || true
            die "PR #$pr checks are incomplete, failed, or timed out; refusing to merge"
        fi
    else
        if ! gh pr checks "$pr" --repo "$REPO" --watch --interval "$CHECK_INTERVAL"; then
            gh pr checks "$pr" --repo "$REPO" || true
            die "PR #$pr checks are incomplete or failed; refusing to merge"
        fi
    fi

    total="$(gh pr checks "$pr" --repo "$REPO" --json name --jq 'length')" \
        || die "could not read PR #$pr checks"
    [ "$total" -gt 0 ] || die "PR #$pr reports no checks; refusing to merge"

    bad="$(gh pr checks "$pr" --repo "$REPO" --json name,state \
        --jq '.[] | select(.state != "SUCCESS" and .state != "SKIPPED" and .state != "NEUTRAL") | "\(.name): \(.state)"')" \
        || die "could not read PR #$pr check states"
    if [ -n "$bad" ]; then
        printf 'not green:\n%s\n' "$bad" >&2
        die "PR #$pr has incomplete or failed checks; refusing to merge"
    fi
    echo "all PR #$pr checks are green"
}

merge_pr() {
    local pr=$1 state merged_at deadline

    echo "merging PR #$pr with GitHub's protections"
    gh pr merge "$pr" --repo "$REPO" --squash --delete-branch \
        || die "GitHub refused the merge (protections, reviews, or checks); no bypass was attempted"

    deadline=$((SECONDS + 120))
    while [ "$SECONDS" -lt "$deadline" ]; do
        state="$(gh pr view "$pr" --repo "$REPO" --json state --jq '.state')" \
            || die "could not read PR #$pr after the merge"
        case "$state" in
            MERGED)
                merged_at="$(gh pr view "$pr" --repo "$REPO" --json mergedAt --jq '.mergedAt // ""')"
                [ -n "$merged_at" ] || die "PR #$pr reports MERGED without a merge time"
                echo "merged PR #$pr at $merged_at"
                return
                ;;
            CLOSED)
                die "PR #$pr was closed without merging"
                ;;
        esac
        sleep 2
    done
    die "PR #$pr did not reach MERGED within 120s"
}

dispatch_release() {
    local pr=$1 base merge_oid main_sha prior_run run_id started rows state

    state="$(gh pr view "$pr" --repo "$REPO" --json state --jq '.state')" \
        || die "could not read PR #$pr state"
    [ "$state" = "MERGED" ] || die "PR #$pr is '$state'; a release dispatch requires merged main"

    base="$(gh pr view "$pr" --repo "$REPO" --json baseRefName --jq '.baseRefName')" \
        || die "could not read PR #$pr base"
    [ "$base" = "$MAIN_BRANCH" ] || die "PR #$pr targets '$base', not '$MAIN_BRANCH'"

    echo "fetching origin/$MAIN_BRANCH"
    git fetch --no-tags origin "$MAIN_BRANCH" >/dev/null \
        || die "could not fetch origin/$MAIN_BRANCH"
    main_sha="$(git rev-parse "refs/remotes/origin/$MAIN_BRANCH")"

    merge_oid="$(gh pr view "$pr" --repo "$REPO" --json mergeCommit --jq '.mergeCommit.oid // ""')" \
        || die "could not read PR #$pr merge commit"
    if [ -n "$merge_oid" ]; then
        git merge-base --is-ancestor "$merge_oid" "$main_sha" \
            || die "PR #$pr merge commit $merge_oid is not on origin/$MAIN_BRANCH"
    fi

    assert_tag_available

    prior_run="$(gh run list --repo "$REPO" --workflow "$WORKFLOW_NAME" --branch "$MAIN_BRANCH" \
        --event workflow_dispatch --limit 1 --json databaseId --jq '.[0].databaseId // empty' 2>/dev/null || true)"

    echo "dispatching $WORKFLOW_FILE from $MAIN_BRANCH ($main_sha)"
    gh workflow run "$WORKFLOW_NAME" --repo "$REPO" --ref "$MAIN_BRANCH" \
        -f "version=$VERSION" -f "build=$BUILD" \
        || die "could not dispatch $WORKFLOW_FILE from $MAIN_BRANCH"

    started=$SECONDS
    run_id=""
    while [ $((SECONDS - started)) -lt "$DISPATCH_WAIT_SECONDS" ]; do
        rows="$(gh run list --repo "$REPO" --workflow "$WORKFLOW_NAME" --branch "$MAIN_BRANCH" \
            --event workflow_dispatch --limit 20 --json databaseId,headSha \
            --jq '.[] | "\(.databaseId) \(.headSha)"' 2>/dev/null || true)"
        run_id="$(printf '%s\n' "$rows" \
            | awk -v prior="$prior_run" -v sha="$main_sha" \
                '$2 == sha && $1 != prior { print $1; exit }')"
        [ -n "$run_id" ] && break
        sleep "$DISPATCH_POLL_SECONDS"
    done
    [ -n "$run_id" ] || die "the CI dispatch produced no run for $main_sha in ${DISPATCH_WAIT_SECONDS}s"

    echo "waiting for Apps job in CI run $run_id (timeout ${RUN_TIMEOUT_SECONDS}s)"
    wait_for_apps "$run_id"
    print_handoff "$run_id"
}

wait_for_apps() {
    local run_id=$1 started=$SECONDS info run_status run_conclusion apps_status apps_conclusion

    while [ $((SECONDS - started)) -lt "$RUN_TIMEOUT_SECONDS" ]; do
        if ! info="$(gh run view "$run_id" --repo "$REPO" --json status,conclusion,jobs \
            --jq '[.status, (.conclusion // ""), ([.jobs[] | select(.name | startswith("Apps"))][0].status // ""), ([.jobs[] | select(.name | startswith("Apps"))][0].conclusion // "")] | @tsv')"; then
            sleep "$RUN_INTERVAL"
            continue
        fi
        IFS=$'\t' read -r run_status run_conclusion apps_status apps_conclusion <<< "$info"

        if [ "$apps_status" = "completed" ]; then
            if [ "$apps_conclusion" = "success" ]; then
                echo "Apps job succeeded in CI run $run_id"
                return
            fi
            die "Apps job in CI run $run_id finished '${apps_conclusion:-unknown}'; not handing off"
        fi
        if [ "$run_status" = "completed" ]; then
            die "CI run $run_id completed without a successful Apps job (Apps: '${apps_conclusion:-missing}', run: '${run_conclusion:-unknown}')"
        fi
        sleep "$RUN_INTERVAL"
    done
    die "CI run $run_id did not finish its Apps job within ${RUN_TIMEOUT_SECONDS}s"
}

print_handoff() {
    local run_id=$1

    printf '\nSigning publisher handoff\n'
    printf '=========================\n'
    printf 'CI run id: %s\n' "$run_id"
    printf 'Version:   %s\n' "$VERSION"
    printf 'Build:     %s\n' "$BUILD"
    printf 'Notes:\n'
    printf '%s\n' "$NOTES" | sed 's/^/  /'
    printf '\nThis helper stops at the unsigned CI artifacts. It does not read or handle any signing key,\n'
    printf 'and it does not sign or publish. The release signer signs run %s and publishes the artifacts.\n' "$run_id"
}

main() {
    parse_args "$@"
    validate_args

    TMP_DIR="$(mktemp -d)"
    trap cleanup EXIT

    require_git
    assert_branch
    require_repo_tools
    assert_no_in_progress_operation
    validate_files
    assert_only_listed_dirty
    assert_tag_available
    require_gh_auth

    stage_files
    commit_files
    push_branch
    create_or_reuse_pr

    if [ "$MERGE" = 1 ]; then
        wait_for_checks "$PR"
        merge_pr "$PR"
        if [ "$RELEASE" = 1 ]; then
            dispatch_release "$PR"
        fi
    else
        echo "PR #$PR is open with checks pending. Re-run with --merge to wait and merge."
        [ "$HANDOFF" = 0 ] || echo "The signing publisher handoff is printed only after --merge --dispatch."
    fi
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    main "$@"
fi
