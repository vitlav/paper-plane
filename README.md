<h1 align="center">
  <img src="data/icons/app.drey.PaperPlane.svg" alt="Paper Plane" width="192" height="192"/>
  <br>
  Paper Plane
</h1>

<p align="center"><strong>Chat over Telegram on a modern and elegant client</strong></p>

<p align="center">
  <a href="https://hosted.weblate.org/engage/paper-plane/">
    <img src="https://hosted.weblate.org/widgets/paper-plane/-/main/svg-badge.svg" alt="Translation status" />
  </a>
  <a href="https://github.com/vitlav/paper-plane/actions/workflows/ci.yml">
    <img src="https://github.com/vitlav/paper-plane/actions/workflows/ci.yml/badge.svg" alt="CI status"/>
  </a>
  <a href="https://repology.org/project/paper-plane/versions">
    <img src="https://repology.org/badge/tiny-repos/paper-plane.svg" alt="Packaging status">
  </a>
  <a href="https://t.me/paperplanechat">
    <img src="https://img.shields.io/static/v1?label=Chat&message=@paperplanechat&color=blue&logo=telegram" alt="Telegram group">
  </a>
</p>

<br>

<p align="center">
  <img width=600 src="data/resources/screenshots/screenshot1.png" alt="Screenshot"/>
</p>

Paper Plane is an alternative Telegram client.
It uses libadwaita for its user interface and strives to meet the design principles of the GNOME desktop.

> [!NOTE]
> This is a maintained continuation of
> [paper-plane-developers/paper-plane](https://github.com/paper-plane-developers/paper-plane),
> which has not been developed since June 2024. See [Why this fork](#why-this-fork).

Paper Plane is still under development and not yet feature-complete.
However, the following things are already working:

- The use of multiple accounts at the same time.
- Viewing text messages, images, stickers and files.
- Sending text messages and images.
- Replying to messages.
- Searching for groups and persons.

## Installation Instructions

<a href="https://repology.org/project/paper-plane/versions">
    <img src="https://repology.org/badge/vertical-allrepos/paper-plane.svg" alt="Packaging status" align="right">
</a>

Paper Plane is an in-development project and it isn't considered stable software yet.

Also, the included API credentials in the Flathub release are still very new and untested. In some cases, your account may end up banned by Telegram (check the `Telegram API Credentials` section below).

You can avoid that by using a custom built version of Paper Plane with provided API credentials via meson options, like [this AUR package](https://aur.archlinux.org/packages/paper-plane-git) which you may prefer using if you use Arch Linux. These API credentials
are much older and thus the risk of getting banned is reduced.

### Flathub Beta

But, if you still feel brave enough, you can install the latest release from `Flathub Beta`. To do this, you need to add the the Flathub Beta remote first
```shell
$ flatpak remote-add --if-not-exists flathub-beta https://flathub.org/beta-repo/flathub-beta.flatpakrepo
```
Then you can install the application by issuing
```shell
$ flatpak install flathub-beta app.drey.PaperPlane
```
Paper Plane can be kept up to date by issuing flatpak's update command like
```shell
$ flatpak update
```

### CI Build (Not Recommended)

You can also grab the latest CI build with test API credentials from [here](https://nightly.link/paper-plane-developers/paper-plane/workflows/ci/main).
Then you need to unzip the archive's content and install the application with the command `flatpak install paper-plane.flatpak`. Keep in mind that these test credentials are even more riskier than those from the Flathub release. Also, you need to manually keep it updated.

## Telegram API Credentials

Telegram requires custom clients to set some credentials for using their API. Paper Plane doesn't provide official API credentials, so the packagers are expected to set their own credentials for distributing the app, obtainable at https://my.telegram.org/. However, Paper Plane includes the Telegram's test credentials by default, which are very limited, but usable (especially for development). However, it's known that Telegram sometimes decides to ban accounts that use such credentials (especially newer accounts). For that reason, it's suggested to use your own API credentials, which can be set by using meson options (see the `Build Instructions` section below).

## Build Instructions

### Gnome Builder

Using Gnome Builder is the easiest way to get the app built without even using the terminal: just clone the repository and press the big "Run" button at the top and it will automatically build all the required dependencies together with the app.

### Meson

#### Prerequisites

The following packages are required to build Paper Plane:

- meson
- cargo
- blueprint-compiler
- GTK >= 4.16
- libadwaita >= 1.6
- GLib >= 2.82
- libshumate >= 1.0.0
- libvpx (development headers)
- rlottie >= 0.2
- TDLib 1.8.65 (the TL schema of every supported TDLib version is kept in `tdlib-rs/tl/api_<version>.tl`)
- [Telegram API Credentials](https://my.telegram.org/) (optional, but recommended)

Additionally, Paper Plane requires the following GStreamer plugins installed in your system to correctly show all media files:

- gstreamer-libav
- gstreamer-plugins-good

#### Instructions

```shell
meson . _build -Dtg_api_id=ID -Dtg_api_hash=HASH
ninja -C _build
sudo ninja -C _build install
```

#### Build modes

Paper Plane can be built in two ways, chosen with the Meson option `tdlib-backend` (the Cargo features `pkg-config` and `download-tdlib`):

- **With the system libraries** (`-Dtdlib-backend=pkg-config`, the default of Meson), for distributions: TDLib, rlottie, GStreamer, libshumate and the GNOME libraries are found with pkg-config, the TDLib API is generated from the TL schema of the system TDLib version (`tdlib-rs/tl/api_<version>.tl`), and nothing is downloaded at build time, so the build works offline (for example with `cargo vendor`d crates).
- **Self-contained** (`-Dtdlib-backend=download-tdlib`, the default of a plain `cargo build`): a prebuilt TDLib is downloaded from GitHub at build time (requires network), and rlottie is built from its sources if pkg-config does not find it. This is meant for a single binary with few external dependencies.

```shell
meson . _build -Dtg_api_id=ID -Dtg_api_hash=HASH -Dtdlib-backend=download-tdlib
ninja -C _build
sudo ninja -C _build install
```

The Flatpak build (`build-aux/app.drey.PaperPlane.Devel.json`) bundles its own TDLib, built from source as a module of the manifest, and finds it with `-Dtdlib-backend=pkg-config`, since a Flatpak build must be offline.

## Why this fork

The original repository has had no commits since June 2024, and its pull
requests are left unreviewed. When we asked in
[issue #575 "project status"](https://github.com/paper-plane-developers/paper-plane/issues/575)
whether someone could be assigned to approve pull requests, the answer was that
reviewing takes real effort and
["if you really want that, you can make a fork"](https://github.com/paper-plane-developers/paper-plane/issues/575#issuecomment-2645812300).
So we did, and we maintain it: the `main` branch of this repository contains

- the upstream `main` branch, including everything merged after v0.1.0-beta.5
  (runtime configurable API credentials, marking messages as read, telling
  TDLib about opened and closed chats, dependency updates);
- every upstream pull request that could be merged:
  [#467](https://github.com/paper-plane-developers/paper-plane/pull/467) (replies chat),
  [#572](https://github.com/paper-plane-developers/paper-plane/pull/572) (doap syntax),
  [#618](https://github.com/paper-plane-developers/paper-plane/pull/618) (translations),
  [#624](https://github.com/paper-plane-developers/paper-plane/pull/624) (README dependencies),
  [#625](https://github.com/paper-plane-developers/paper-plane/pull/625) (secret chat style),
  [#631](https://github.com/paper-plane-developers/paper-plane/pull/631) (old GL renderer in the Flatpak),
  [#644](https://github.com/paper-plane-developers/paper-plane/pull/644) (gtk-rs 0.9 and libadwaita-rs 0.7);
- a port to [tdlib-rs](https://github.com/FedericoBruzzone/tdlib-rs) and the
  current TDLib: it builds against TDLib 1.8.65, and the API is generated from
  the TL schema of the system TDLib;
- fixes found while testing: clean shutdown of the TDLib clients, separate
  sessions for the test data centers, no panics on unsupported authorization
  states, and a chat history that works with a stock GTK.

Pull requests that are drafts or need a rebase before they can be merged
([#508](https://github.com/paper-plane-developers/paper-plane/pull/508)/[#591](https://github.com/paper-plane-developers/paper-plane/pull/591),
[#523](https://github.com/paper-plane-developers/paper-plane/pull/523)/[#470](https://github.com/paper-plane-developers/paper-plane/pull/470)
and others) are tracked, and new pull requests to the original repository are
reviewed and merged here.

Another fork was announced in
[issue #646](https://github.com/paper-plane-developers/paper-plane/issues/646)
([Sk7Str1p3/PaperPlane](https://github.com/Sk7Str1p3/PaperPlane)); its main
branch has no changes besides a Nix development shell. The fork is maintained by
the ALT Linux packager of Paper Plane.

## Contribution

Any type of participation is encouraged. If you want to translate, you can refer to [our weblate project](https://hosted.weblate.org/engage/paper-plane). But also design and art contributions are welcome. For this [our design repository](https://github.com/paper-plane-developers/paper-plane-designs) is the first place to go.

If you want to contribute code, please keep your commits in the style of [conventional commits](https://www.conventionalcommits.org/en/v1.0.0). The only difference we make is that we capitalize the actual description after the colon ":" at the beginning of the sentence.


## Acknowledgment

The general code architecture was heavily inspired by [Fractal](https://gitlab.gnome.org/GNOME/fractal).

Also, some logic is inspired by [Telegram X](https://github.com/TGX-Android/Telegram-X), which helps to understand how to use some TDLib features correctly and to their fullest potential.
