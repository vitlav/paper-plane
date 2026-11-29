#!/bin/bash
# Prepare a release of Paper Plane: a branch release/vVERSION with the commit
# that raises the version and describes the release. Nothing is pushed, tagged
# or published; the branch goes to a pull request, and the tag vVERSION is put
# on its merge commit by the maintainer (the tag runs the release job of CI).
#
#   build-aux/release.sh [--dry-run] [--since TAG] VERSION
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
set -eu

die() { echo "release.sh: $*" >&2; exit 1; }

dry_run=0
since=
while [ $# -gt 0 ]; do
    case $1 in
    --dry-run) dry_run=1 ;;
    --since) since=${2:?--since needs a tag}; shift ;;
    -h|--help) sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) version=$1 ;;
    esac
    shift
done
[ -n "${version:-}" ] || die "no VERSION (see --help)"
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$ ]] ||
    die "VERSION $version is not like 0.1.0 or 0.1.0-beta.7"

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
pull request, and after the merge tag the merge commit:
  git tag -s v$version -m "Paper Plane $version" && git push origin v$version
EOF
fi
