#!/bin/bash
# Prepare and tag a release of Paper Plane.
#
#   build-aux/release.sh [--dry-run] [--since TAG] VERSION
#   build-aux/release.sh --tag [--no-wait] VERSION
#
# Without --tag: a branch release/vVERSION with the commit that raises the
# version and describes the release, for a pull request. Nothing is pushed,
# tagged or published.
#
#   VERSION     the new version, for example 0.1.0-beta.7
#   --dry-run   do everything in a temporary worktree and show the result
#               (the commit and the diff), leaving the repository as it was
#   --since TAG the tag the release notes start from (default: the last v* tag
#               reachable from HEAD)
#
# What it does:
#   1. raises the version in meson.build, Cargo.toml and Cargo.lock;
#   2. adds a <release> to data/app.drey.PaperPlane.metainfo.xml.in.in from the
#      Conventional Commits since the last tag (feat, fix and perf; the others
#      are not for users), with the date of today;
#   3. checks po/POTFILES.in (build-aux/check-packaging.py), the syntax of
#      every translation and the files of po/LINGUAS, and reports how complete
#      the translations are;
#   4. commits it all as "chore(release): Release VERSION" on the new branch.
#
# Edit the generated notes before the pull request: the commit subjects are
# only a start, and the notes are read by users.
#
# With --tag, after the release pull request is merged: everything else of the
# release, with no git remote needed.
#   1. fetches main from the repository (PAPER_PLANE_REPO, default
#      git@github.com:vitlav/paper-plane.git) and checks that its meson.build
#      has VERSION;
#   2. signs the tag vVERSION on the tip of main and pushes it, which starts
#      the release job of CI; if the tag is already there (a second run, to
#      finish a release), checks that the tag has VERSION and goes on;
#   3. unless --no-wait, and if gh is installed and logged in: waits for CI,
#      downloads the files of the draft release into $TMPDIR, checks their
#      sha256sum, signs the tarball (GPG, default gpg2) and uploads the .asc to
#      the draft (replacing an old one), sets the release notes from the
#      metainfo of the tag as Markdown, then asks whether to publish the draft.
set -eu

die() { echo "release.sh: $*" >&2; exit 1; }

dry_run=0
tag_mode=0
wait_ci=1
since=
while [ $# -gt 0 ]; do
    case $1 in
    --dry-run) dry_run=1 ;;
    --since) since=${2:?--since needs a tag}; shift ;;
    --tag) tag_mode=1 ;;
    --no-wait) wait_ci=0 ;;
    -h|--help) sed -n '2,/^set -eu/s/^# \{0,1\}//p' "$0" | sed '/^set -eu/d'; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) version=$1 ;;
    esac
    shift
done
[ -n "${version:-}" ] || die "no VERSION (see --help)"
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$ ]] ||
    die "VERSION $version is not like 0.1.0 or 0.1.0-beta.7"

# --tag: sign and push the tag on main, then finish the draft release
if [ "$tag_mode" = 1 ]; then
    : "${TMPDIR:?TMPDIR is not set}"
    repo_url=${PAPER_PLANE_REPO:-git@github.com:vitlav/paper-plane.git}
    gh_repo=$(echo "$repo_url" | sed -E 's#^(git@github\.com:|https://github\.com/)##; s#\.git$##')
    tag=v$version
    name=paper-plane-$version

    meson_version() {
        git show "$1:meson.build" | sed -n "0,/^  version: '\([^']*\)',/s//\1/p"
    }

    if git ls-remote --exit-code --tags "$repo_url" "refs/tags/$tag" >/dev/null; then
        git fetch -q "$repo_url" "refs/tags/$tag" || die "cannot fetch $tag from $repo_url"
        commit=$(git rev-parse "FETCH_HEAD^{commit}")
        [ "$(meson_version "$commit")" = "$version" ] ||
            die "the tag $tag in $repo_url has the version $(meson_version "$commit"), not $version"
        git log -1 --format="The tag $tag is already in $repo_url, on %h %s: finishing the release" "$commit"
    else
        git fetch -q "$repo_url" main || die "cannot fetch main from $repo_url"
        commit=$(git rev-parse FETCH_HEAD)
        main_version=$(meson_version "$commit")
        [ "$main_version" = "$version" ] ||
            die "main of $repo_url has the version $main_version, not $version: merge the release pull request first"
        git rev-parse -q --verify "refs/tags/$tag" >/dev/null &&
            die "the tag $tag exists here but not in $repo_url: delete it (git tag -d $tag) and run again"

        git log -1 --format="Tagging $tag on main: %h %s" "$commit"
        git tag -s "$tag" -m "Paper Plane $version" "$commit"
        git push "$repo_url" "refs/tags/$tag"
        echo "Pushed $tag; CI: https://github.com/$gh_repo/actions"
    fi

    if [ "$wait_ci" = 0 ]; then
        exit 0
    fi
    if ! command -v gh >/dev/null || ! gh auth status >/dev/null 2>&1; then
        echo "gh is not installed or not logged in: check the draft at https://github.com/$gh_repo/releases, sign $name.tar.xz and upload the .asc yourself"
        exit 0
    fi

    echo "Waiting for the CI run of $tag..."
    run=
    for _ in $(seq 60); do
        run=$(gh run list -R "$gh_repo" --workflow ci.yml --branch "$tag" --limit 1 --json databaseId --jq '.[0].databaseId // empty')
        [ -n "$run" ] && break
        sleep 10
    done
    [ -n "$run" ] || die "no CI run of $tag after 10 minutes: see https://github.com/$gh_repo/actions"
    gh run watch -R "$gh_repo" "$run" --exit-status --interval 30 >/dev/null ||
        die "the CI run of $tag failed: https://github.com/$gh_repo/actions/runs/$run"

    gh release view "$tag" -R "$gh_repo" >/dev/null 2>&1 ||
        die "no release $tag: run the Release job of https://github.com/$gh_repo/actions/runs/$run again and then this script"
    dir=$(mktemp -d "$TMPDIR/$name.XXXXXX")
    trap 'rm -rf "$dir"' EXIT
    gh release download "$tag" -R "$gh_repo" -D "$dir" -p "$name.tar.xz" -p "$name.tar.xz.sha256sum" -p "$name-*.flatpak"
    (cd "$dir" && sha256sum -c "$name.tar.xz.sha256sum")
    ${GPG:-gpg2} --armor --detach-sign -o "$dir/$name.tar.xz.asc" "$dir/$name.tar.xz"
    gh release upload "$tag" -R "$gh_repo" --clobber "$dir/$name.tar.xz.asc"

    # the release notes of the metainfo, as Markdown
    git show "$commit:data/app.drey.PaperPlane.metainfo.xml.in.in" > "$dir/metainfo.xml"
    python3 -I - "$dir/metainfo.xml" > "$dir/notes.md" <<'EOF'
import sys
import xml.etree.ElementTree as ET

description = ET.parse(sys.argv[1]).getroot().find("releases/release/description")
lines = []
for element in description:
    if element.tag == "p":
        lines += ["".join(element.itertext()).strip(), ""]
    elif element.tag in ("ul", "ol"):
        lines += ["- " + "".join(item.itertext()).strip() for item in element] + [""]
print("\n".join(lines).rstrip())
EOF
    gh release edit "$tag" -R "$gh_repo" --notes-file "$dir/notes.md" >/dev/null
    echo "The draft has the signature and the notes: $(gh release view "$tag" -R "$gh_repo" --json url --jq .url)"
    printf 'Publish the release %s now? [y/N] ' "$tag"
    read -r answer
    case $answer in
    [yYдД]*) gh release edit "$tag" -R "$gh_repo" --draft=false && echo "Published." ;;
    *) echo "Left as a draft: publish it on GitHub, or run this again." ;;
    esac
    exit 0
fi

cd "$(dirname "$0")/.."
ROOT=$PWD
branch=release/v$version
[ -z "$(git status --porcelain --untracked-files=no)" ] || die "the working tree has uncommitted changes"
git rev-parse -q --verify "refs/heads/$branch" >/dev/null && die "the branch $branch exists"
git rev-parse -q --verify "refs/tags/v$version" >/dev/null && die "the tag v$version exists"

since=${since:-$(git describe --tags --abbrev=0 --match 'v*')}
git rev-parse -q --verify "refs/tags/$since" >/dev/null || die "no tag $since"

if [ "$dry_run" = 1 ]; then
    : "${TMPDIR:?TMPDIR is not set}"
    work=$(mktemp -d "$TMPDIR/release-dry-run.XXXXXX")
    trap 'git -C "$ROOT" worktree remove --force "$work" 2>/dev/null || true; rm -rf "$work"' EXIT
    git worktree add -q --detach "$work" HEAD
    cd "$work"
fi
# A dry run stays on the detached HEAD of its worktree: branches are shared
# with the repository.
[ "$dry_run" = 1 ] || git switch -q -c "$branch"

# The metainfo and the Flatpak/distribution tools write pre-releases with ~.
appstream_version=${version/-/\~}

# 1. The version
sed -i "0,/^  version: '[^']*',/s//  version: '$version',/" meson.build
sed -i "0,/^version = \"[^\"]*\"/s//version = \"$version\"/" Cargo.toml
python3 - "$version" <<'EOF'
import re
import sys

version = sys.argv[1]
text = open("Cargo.lock").read()
text, n = re.subn(r'(\[\[package\]\]\nname = "paper-plane"\nversion = )"[^"]*"', rf'\1"{version}"', text)
if n != 1:
    sys.exit("release.sh: the paper-plane package is not in Cargo.lock")
open("Cargo.lock", "w").write(text)
EOF

# 2. The notes from the Conventional Commits since the last tag
metainfo=data/app.drey.PaperPlane.metainfo.xml.in.in
date=$(LC_ALL=C date +%Y-%m-%d)
subjects=$(mktemp "${TMPDIR:?TMPDIR is not set}/release-subjects.XXXXXX")
git log --no-merges --format='%s' "$since..HEAD" > "$subjects"
python3 - "$version" "$appstream_version" "$date" "$metainfo" "$subjects" <<'EOF'
import re
import sys
from xml.sax.saxutils import escape

version, appstream_version, date, metainfo, subjects = sys.argv[1:6]
pattern = re.compile(r"^(?P<type>[a-z]+)(\((?P<scope>[^)]*)\))?(?P<breaking>!)?: (?P<text>.+)$")
titles = {"feat": "New", "fix": "Fixed", "perf": "Faster"}
groups = {kind: [] for kind in titles}
for line in open(subjects):
    m = pattern.match(line.strip())
    if not m or m["type"] not in groups:
        continue
    text = m["text"].strip().rstrip(".")
    entry = escape(text[0].upper() + text[1:]) + "."
    if entry not in groups[m["type"]]:
        groups[m["type"]].append(entry)

items = [f"          <li>{titles[kind]}: {entry}</li>" for kind in titles for entry in groups[kind]]
if not items:
    items = ["          <li>TODO: describe the changes.</li>"]
newline = "\n"
release = f"""    <release version="{appstream_version}" date="{date}">
      <description translate="no">
        <p>TODO: one sentence about this release, Paper Plane {version}:</p>
        <ul>
{newline.join(items)}
        </ul>
      </description>
    </release>
"""
text = open(metainfo).read()
if f'<release version="{appstream_version}"' in text:
    sys.exit(f"release.sh: {metainfo} has the release {appstream_version}")
marker = "  <releases>\n"
if marker not in text:
    sys.exit(f"release.sh: no <releases> in {metainfo}")
open(metainfo, "w").write(text.replace(marker, marker + release, 1))
print(f"notes: {len(items)} entries since the last tag", file=sys.stderr)
EOF
rm -f "$subjects"

# 3. POTFILES and the translations
status=0
python3 build-aux/check-packaging.py . > "$subjects.check" 2>&1 || status=1
grep -v '^ok' "$subjects.check" >&2 || true
rm -f "$subjects.check"
while read -r lang; do
    [ -n "$lang" ] || continue
    [ -f "po/$lang.po" ] || { echo "release.sh: po/LINGUAS has $lang, but there is no po/$lang.po" >&2; status=1; }
done < po/LINGUAS
echo "translations (msgfmt --check-format):"
for po in po/*.po; do
    lang=$(basename "$po" .po)
    grep -qx "$lang" po/LINGUAS || echo "release.sh: $po is not in po/LINGUAS" >&2
    if stats=$(LC_ALL=C msgfmt --check-format --statistics -o /dev/null "$po" 2>&1); then
        echo "  $lang: $stats"
    else
        echo "release.sh: $po: $stats" >&2
        status=1
    fi
done
[ "$status" = 0 ] || die "the checks of POTFILES or of the translations failed (see above)"

# 4. The commit
git add meson.build Cargo.toml Cargo.lock "$metainfo"
git commit -q -m "chore(release): Release $version"

echo
echo "Branch $branch: $(git log -1 --format='%h %s')"
git show --stat --format= HEAD
if [ "$dry_run" = 1 ]; then
    git show --format= HEAD -- "$metainfo" meson.build Cargo.toml
    echo "(dry run: nothing was changed in $ROOT)"
else
    cat <<EOF

Next: edit the notes in $metainfo (amend the commit), push the branch to a
pull request, and after the merge:
  build-aux/release.sh --tag $version
EOF
fi
