subdir('ui')

global_conf = configuration_data()
global_conf.set_quoted('APP_ID', application_id)
global_conf.set_quoted('PKGDATADIR', pkgdatadir)
global_conf.set_quoted('PROFILE', profile)
global_conf.set_quoted('VERSION', version + version_suffix)
global_conf.set_quoted('GETTEXT_PACKAGE', gettext_package)
global_conf.set_quoted('LOCALEDIR', localedir)
global_conf.set('TG_API_ID', tg_api_id)
global_conf.set_quoted('TG_API_HASH', tg_api_hash)
config = configure_file(
  input: 'config.rs.in',
  output: 'config.rs',
  configuration: global_conf
)
# Copy the config.rs output to the source directory.
run_command(
  'cp',
  meson.project_build_root() / 'src' / 'config.rs',
  meson.project_source_root() / 'src' / 'config.rs',
  check: true
)

cargo_options = [ '--manifest-path', meson.project_source_root() / 'Cargo.toml' ]
cargo_options += [ '--target-dir', meson.project_build_root() / 'src' ]

if get_option('profile') == 'default'
  cargo_options += [ '--release' ]
  rust_target = 'release'
  message('Building in release mode')
else
  rust_target = 'debug'
  message('Building in debug mode')
endif

# Select how TDLib is located at build time.
# - "pkg-config" (default): locates a system-installed TDLib via pkg-config
#   (offline; distributions, and the Flatpak, which builds its own TDLib).
# - "local-tdlib": the TDLib installed into local-tdlib-path (offline; the
#   Flatpak, and a single binary with -Dtdlib-static=true).
# - "download-tdlib": fetches a prebuilt TDLib binary from GitHub (needs network).
#
# Select where tlottie, the renderer of animated stickers, comes from.
# - "system" (default): the system libtlottie, found with pkg-config.
# - "bundled": the tlottie crate, built into the binary.
#
# The default features of Cargo.toml (a self-contained binary) are not used,
# so that both choices are explicit.
if get_option('tdlib-backend') == 'pkg-config'
  tdlib_feature = 'pkg-config'
elif get_option('tdlib-backend') == 'local-tdlib'
  tdlib_feature = 'local-tdlib'
else
  tdlib_feature = 'download-tdlib'
endif
if get_option('tdlib-static')
  tdlib_feature += ',static-tdlib'
endif
if get_option('sticker-renderer') == 'system'
  renderer_feature = 'tlottie'
else
  renderer_feature = 'tlottie-bundled'
endif
cargo_features = [
  '--no-default-features',
  '--features', tdlib_feature + ',' + renderer_feature,
]
cargo_options += cargo_features

cargo_env = [ 'CARGO_HOME=' + meson.project_build_root() / 'cargo-home' ]
if get_option('tdlib-backend') == 'local-tdlib'
  # The build script of the application uses tdlib-rs, which links the
  # libtdjson of the prefix, so it needs to find it when it runs.
  cargo_env += [
    'LOCAL_TDLIB_PATH=' + local_tdlib_path,
    'LD_LIBRARY_PATH=' + local_tdlib_path / 'lib',
  ]
endif

custom_target(
  'cargo-build',
  build_by_default: true,
  build_always_stale: true,
  output: meson.project_name(),
  console: true,
  install: true,
  install_dir: bindir,
  depends: resources,
  command: [
    'env',
    cargo_env,
    cargo, 'build',
    cargo_options,
    '&&',
    'cp', 'src' / rust_target / meson.project_name(), '@OUTPUT@',
  ]
)

cargo = find_program('cargo', required: true)
cargo_target_dir = meson.project_build_root() / 'target'
cargo_home = meson.project_build_root() / 'cargo-home'
manifest_path = meson.project_source_root() / 'Cargo.toml'
test (
  'clippy',
  cargo,
  args: [
    'clippy',
    '--manifest-path=@0@'.format(manifest_path),
    '--target-dir=@0@'.format(cargo_target_dir),
    cargo_features,
    '--',
    '-D',
    'warnings',
  ],
  # PATH and LIBCLANG_PATH come from the environment (the build-options of
  # the Flatpak manifest, or the environment of the build).
  env: cargo_env,
  timeout: 300, # Give cargo more time
)

# Checks of the GtkBuilder files against the GTK and libadwaita of the system:
# without a patched GTK, an unknown property only shows up as a critical
# warning when the widget is created, and the widget then panics.
python3 = find_program('python3', required: false)
if python3.found()
  test(
    'validate-ui',
    python3,
    args: [
      meson.project_source_root() / 'build-aux' / 'validate-ui.py',
      meson.current_source_dir() / 'ui',
      meson.current_build_dir() / 'ui',
      meson.project_build_root() / 'data' / 'resources',
    ],
    depends: [resources, ui_resources],
    suite: 'ui',
  )
endif

# Unit tests, among them the one that builds every widget template (it needs
# a display and is skipped without one).
test(
  'cargo-test',
  cargo,
  args: [
    'test',
    '--manifest-path=@0@'.format(manifest_path),
    '--target-dir=@0@'.format(meson.project_build_root() / 'src'),
    cargo_features,
    '--',
    '--test-threads=1',
    '--nocapture',
  ],
  env: cargo_env + [
    'PAPER_PLANE_RESOURCES=@0@'.format(meson.project_build_root() / 'data' / 'resources' / 'resources.gresource'),
    'PAPER_PLANE_UI_RESOURCES=@0@'.format(meson.current_build_dir() / 'ui' / 'ui-resources.gresource'),
    'PAPER_PLANE_SCHEMA_DIR=@0@'.format(meson.project_build_root() / 'data'),
    # Widgets that read the settings find the schema of the build directory,
    # and nothing is written to the settings of the user.
    'GSETTINGS_SCHEMA_DIR=@0@'.format(meson.project_build_root() / 'data'),
    'GSETTINGS_BACKEND=memory',
  ],
  depends: [resources, ui_resources, compiled_schemas],
  suite: 'ui',
  timeout: 1800,
)
