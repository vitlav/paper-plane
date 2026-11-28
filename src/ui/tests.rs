//! Builds every composite template of the application.
//!
//! A template that does not match the GTK and libadwaita it runs on (an
//! unknown property, signal or object type) is only reported as a critical
//! warning when a widget is created, and the widget then panics on the first
//! access of a template child. This test builds the template of every template
//! class, so such errors are found without logging in.
//!
//! It needs a display and the compiled resources of the build directory:
//! `PAPER_PLANE_RESOURCES` and `PAPER_PLANE_UI_RESOURCES` point to the
//! `.gresource` files (meson test sets them), otherwise the installed ones are
//! used.

use std::sync::Mutex;

use gtk::gio;
use gtk::glib;
use gtk::glib::translate::IntoGlib;
use gtk::prelude::*;

use crate::config;

const UI_PREFIX: &str = "/app/drey/paper-plane/ui";

/// Classes that need a running application (a client manager with TDLib
/// clients) to be created. The application creates them on start-up, so a
/// plain start of the application checks their templates.
const NEED_APPLICATION: &[&str] = &["PaplClientManagerView", "PaplWindow"];

static MESSAGES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn register_resources(var: &str, default: &str) {
    let path = std::env::var(var).unwrap_or_else(|_| default.to_owned());
    let resource = gio::Resource::load(&path)
        .unwrap_or_else(|e| panic!("Could not load the resources {path}: {e}"));
    gio::resources_register(&resource);
}

fn ui_files(path: &str, files: &mut Vec<String>) {
    let children = gio::resources_enumerate_children(path, gio::ResourceLookupFlags::NONE).unwrap();

    for child in children {
        let child_path = format!("{path}/{child}");
        if child.ends_with('/') {
            ui_files(child_path.trim_end_matches('/'), files);
        } else if child.ends_with(".ui") {
            files.push(child_path);
        }
    }
}

fn template_classes() -> Vec<(String, String)> {
    let mut files = vec![];
    ui_files(UI_PREFIX, &mut files);
    files.sort();

    let mut classes = vec![];
    for file in files {
        let bytes = gio::resources_lookup_data(&file, gio::ResourceLookupFlags::NONE).unwrap();
        let text = String::from_utf8_lossy(&bytes);

        if let Some(start) = text.find("<template class=\"") {
            let rest = &text[start + "<template class=\"".len()..];
            let class = rest[..rest.find('"').unwrap()].to_owned();
            classes.push((file, class));
        }
    }

    classes
}

/// All the checks that need GTK.
///
/// GTK can only be used from the thread that initialized it, while the test
/// harness runs every test in a thread of its own, so they all run within
/// this single test.
#[test]
fn gtk() {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
        // Test runs that are meant to run them (see tests/e2e/README.md) set this, so
        // that a missing display cannot silently skip them.
        assert!(
            std::env::var_os("PAPER_PLANE_REQUIRE_DISPLAY").is_none(),
            "No display, but PAPER_PLANE_REQUIRE_DISPLAY is set"
        );
        eprintln!("No display: skipping the GTK tests");
        return;
    }

    glib::log_set_writer_func(|level, fields| {
        let field = |key: &str| {
            fields
                .iter()
                .find(|f| f.key() == key)
                .and_then(|f| f.value_str())
                .unwrap_or_default()
                .to_owned()
        };
        let line = format!(
            "{}: {:?}: {}",
            field("GLIB_DOMAIN"),
            level,
            field("MESSAGE")
        );
        eprintln!("{line}");

        if matches!(
            level,
            glib::LogLevel::Error | glib::LogLevel::Critical | glib::LogLevel::Warning
        ) && matches!(
            field("GLIB_DOMAIN").as_str(),
            "Gtk" | "Adwaita" | "GLib-GObject"
        ) {
            MESSAGES.lock().unwrap().push(line);
        }

        glib::LogWriterOutput::Handled
    });

    adw::init().expect("Failed to init GTK/libadwaita");
    super::init();

    register_resources("PAPER_PLANE_RESOURCES", config::RESOURCES_FILE);
    register_resources("PAPER_PLANE_UI_RESOURCES", config::UI_RESOURCES_FILE);

    templates_build_without_warnings();
    waveform_widget();
    crate::application::gtk_check();
    super::window::gtk_check();
    crate::expressions::gtk_check();
    super::client_view::gtk_check();
    crate::utils::gtk_check();
    super::texture_loader::gtk_check();
    super::components::sticker_gtk_check();
    super::session::gtk_checks();
}

fn templates_build_without_warnings() {
    let classes = template_classes();
    assert!(
        classes.len() > 40,
        "Only {} templates found under {UI_PREFIX}",
        classes.len()
    );

    let mut failures = vec![];
    for (file, class) in classes {
        if NEED_APPLICATION.contains(&class.as_str()) {
            eprintln!("{file}: {class}: skipped, needs a running application");
            continue;
        }
        eprintln!("{file}: {class}");

        let Some(type_) = glib::Type::from_name(&class) else {
            failures.push(format!("{file}: template class {class} is not registered"));
            continue;
        };

        let is_abstract = unsafe {
            glib::gobject_ffi::g_type_test_flags(
                type_.into_glib(),
                glib::gobject_ffi::G_TYPE_FLAG_ABSTRACT,
            ) != glib::ffi::GFALSE
        };
        if is_abstract {
            // built as the parent template of its subclasses
            eprintln!("  abstract, skipped");
            continue;
        }

        MESSAGES.lock().unwrap().clear();

        // Only the instance initialization, which builds the template, runs:
        // most widgets need objects of a logged-in session as construct
        // properties. The half-made instance is leaked on purpose.
        unsafe {
            glib::gobject_ffi::g_type_create_instance(type_.into_glib());
        }

        for message in MESSAGES.lock().unwrap().drain(..) {
            failures.push(format!("{file} ({class}): {message}"));
        }
    }

    assert!(
        failures.is_empty(),
        "Templates with errors:\n{}",
        failures.join("\n")
    );
}

fn waveform_widget() {
    eprintln!("waveform widget");

    let waveform: super::Waveform = glib::Object::new();
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    waveform.connect_notify_local(
        Some("waveform"),
        glib::clone!(
            #[strong]
            notified,
            move |_, _| notified.set(notified.get() + 1)
        ),
    );

    // 8 samples of 5 bits, all at the maximum, in base64
    let data = glib::base64_encode(&[0xff; 5]).to_string();
    waveform.set_waveform(&data);
    waveform.set_waveform(&data);
    assert_eq!(waveform.waveform(), data);
    assert_eq!(
        notified.get(),
        1,
        "setting the same waveform must not notify"
    );

    waveform.set_progress(0.5);
    assert_eq!(waveform.progress(), 0.5);
    waveform.set_progress(2.0);
    assert_eq!(waveform.progress(), 1.0, "the progress is clamped");
}
