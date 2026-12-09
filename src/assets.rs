use gtk4 as gtk;
use gtk4::{gdk, glib};

pub const APP_ID: &str = "io.github.yotsuba.Converter";
pub const YOTSUBA_ICON_BYTES: &[u8] = include_bytes!("../assets/yotsuba-icon.png");

pub fn install_custom_icons() {
    let base = std::env::temp_dir().join("yotsuba_webm_converter_icons");
    let actions_dir = base.join("hicolor/scalable/actions");
    let apps_dir = base.join("hicolor/256x256/apps");
    let _ = std::fs::create_dir_all(&actions_dir);
    let _ = std::fs::create_dir_all(&apps_dir);

    let icons: &[(&str, &str)] = &[
        (
            "crop-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M7 15.5C7 16.2797 7.59489 16.9204 8.35554 16.9931L8.5 17H21C21.5523 17 22 17.4477 22 18C22 18.5128 21.614 18.9355 21.1166 18.9933L21 19H19V21C19 21.5523 18.5523 22 18 22C17.4872 22 17.0645 21.614 17.0067 21.1166L17 21V19H8.5C6.63144 19 5.10487 17.5357 5.00518 15.692L5 15.5V7H3C2.44772 7 2 6.55228 2 6C2 5.48716 2.38604 5.06449 2.88338 5.00673L3 5H5V3C5 2.44772 5.44772 2 6 2C6.51284 2 6.93551 2.38604 6.99327 2.88338L7 3V15.5ZM8 5H15.5C17.3686 5 18.8951 6.46428 18.9948 8.30796L19 8.5V16H17V8.5C17 7.7203 16.4051 7.07955 15.6445 7.00687L15.5 7H8V5Z"/></svg>"##,
        ),
        (
            "mediainfo-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M12.0016 1.99902C17.5253 1.99902 22.0031 6.47687 22.0031 12.0006C22.0031 17.5243 17.5253 22.0021 12.0016 22.0021C6.47785 22.0021 2 17.5243 2 12.0006C2 6.47687 6.47785 1.99902 12.0016 1.99902ZM12.0016 3.49902C7.30627 3.49902 3.5 7.3053 3.5 12.0006C3.5 16.6959 7.30627 20.5021 12.0016 20.5021C16.6968 20.5021 20.5031 16.6959 20.5031 12.0006C20.5031 7.3053 16.6968 3.49902 12.0016 3.49902ZM12 10.5C12.4142 10.5 12.75 10.8358 12.75 11.25V16.25C12.75 16.6642 12.4142 17 12 17C11.5858 17 11.25 16.6642 11.25 16.25V11.25C11.25 10.8358 11.5858 10.5 12 10.5ZM12 9C12.5523 9 13 8.55229 13 8C13 7.44772 12.5523 7 12 7C11.4477 7 11 7.44772 11 8C11 8.55229 11.4477 9 12 9Z"/></svg>"##,
        ),
        (
            "fluent-play-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M5 5.27368C5 3.56682 6.82609 2.48151 8.32538 3.2973L20.687 10.0235C22.2531 10.8756 22.2531 13.124 20.687 13.9762L8.32538 20.7024C6.82609 21.5181 5 20.4328 5 18.726V5.27368Z"/></svg>"##,
        ),
        (
            "fluent-pause-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M5.74609 3C4.7796 3 3.99609 3.7835 3.99609 4.75V19.25C3.99609 20.2165 4.7796 21 5.74609 21H9.24609C10.2126 21 10.9961 20.2165 10.9961 19.25V4.75C10.9961 3.7835 10.2126 3 9.24609 3H5.74609ZM14.7461 3C13.7796 3 12.9961 3.7835 12.9961 4.75V19.25C12.9961 20.2165 13.7796 21 14.7461 21H18.2461C19.2126 21 19.9961 20.2165 19.9961 19.25V4.75C19.9961 3.7835 19.2126 3 18.2461 3H14.7461Z"/></svg>"##,
        ),
        (
            "fluent-previous-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M3 3.75C3 3.33579 3.33579 3 3.75 3C4.16421 3 4.5 3.33579 4.5 3.75V20.25C4.5 20.6642 4.16421 21 3.75 21C3.33579 21 3 20.6642 3 20.25V3.75ZM20.9999 4.753C20.9999 3.34519 19.4221 2.51363 18.2608 3.30937L7.76231 10.5028C6.75214 11.1949 6.74694 12.6839 7.75226 13.3831L18.2507 20.6847C19.4111 21.4917 20.9999 20.6613 20.9999 19.248V4.753Z"/></svg>"##,
        ),
        (
            "fluent-next-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M3.0001 4.753C3.0001 3.34519 4.57791 2.51363 5.73926 3.30937L16.2377 10.5028C17.2479 11.1949 17.2531 12.6839 16.2478 13.3831L5.7493 20.6847C4.58897 21.4917 3.0001 20.6613 3.0001 19.248V4.753ZM21 3.75C21 3.33579 20.6642 3 20.25 3C19.8358 3 19.5 3.33579 19.5 3.75V20.25C19.5 20.6642 19.8358 21 20.25 21C20.6642 21 21 20.6642 21 20.25V3.75Z"/></svg>"##,
        ),
        (
            "fluent-rewind-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M10.0295 4.36156C11.0035 3.53258 12.5017 4.22481 12.5017 5.50387V9.49331L18.5295 4.36324C19.5035 3.53426 21.0017 4.22649 21.0017 5.50555V18.4984C21.0017 19.3769 20.2949 19.9786 19.5367 20.0007H19.4503C19.1321 19.9914 18.8092 19.8788 18.5295 19.6408L12.5017 14.5109V18.4968C12.5017 19.7758 11.0036 20.468 10.0295 19.6391L2.61973 13.3332C1.79864 12.6344 1.79863 11.3666 2.6197 10.6678L10.0295 4.36156Z"/></svg>"##,
        ),
        (
            "fluent-fast-forward-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M13.9705 4.36254C12.9964 3.53356 11.4983 4.22579 11.4983 5.50484V9.49345L5.47047 4.36337C4.49642 3.53439 2.99829 4.22663 2.99829 5.50568V18.4986C2.99829 19.3771 3.70501 19.9787 4.46325 20.0008H4.54961C4.86785 19.9915 5.19075 19.8789 5.47044 19.6409L11.4983 14.5111V18.4977C11.4983 19.7768 12.9964 20.469 13.9704 19.6401L21.3802 13.3342C22.2013 12.6354 22.2013 11.3675 21.3803 10.6688L13.9705 4.36254Z"/></svg>"##,
        ),
        (
            "fluent-chevron-left-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M15.7071 4.29289C16.0976 4.68342 16.0976 5.31658 15.7071 5.70711L9.41421 12L15.7071 18.2929C16.0976 18.6834 16.0976 19.3166 15.7071 19.7071C15.3166 20.0976 14.6834 20.0976 14.2929 19.7071L7.29289 12.7071C6.90237 12.3166 6.90237 11.6834 7.29289 11.2929L14.2929 4.29289C14.6834 3.90237 15.3166 3.90237 15.7071 4.29289Z"/></svg>"##,
        ),
        (
            "fluent-chevron-right-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M8.29289 4.29289C7.90237 4.68342 7.90237 5.31658 8.29289 5.70711L14.5858 12L8.29289 18.2929C7.90237 18.6834 7.90237 19.3166 8.29289 19.7071C8.68342 20.0976 9.31658 20.0976 9.70711 19.7071L16.7071 12.7071C17.0976 12.3166 17.0976 11.6834 16.7071 11.2929L9.70711 4.29289C9.31658 3.90237 8.68342 3.90237 8.29289 4.29289Z"/></svg>"##,
        ),
        (
            "fluent-set-start-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M6 3C5.48716 3 5.06449 3.38604 5.00673 3.88338L5 4V20C5 20.5523 5.44772 21 6 21C6.51284 21 6.93551 20.614 6.99327 20.1166L7 20V4C7 3.44772 6.55228 3 6 3ZM18.7071 3.29289C18.3466 2.93241 17.7794 2.90468 17.3871 3.2097L17.2929 3.29289L9.29289 11.2929C8.93241 11.6534 8.90468 12.2206 9.2097 12.6129L9.29289 12.7071L17.2929 20.7071C17.6834 21.0976 18.3166 21.0976 18.7071 20.7071C19.0676 20.3466 19.0953 19.7794 18.7903 19.3871L18.7071 19.2929L11.4142 12L18.7071 4.70711C19.0976 4.31658 19.0976 3.68342 18.7071 3.29289Z"/></svg>"##,
        ),
        (
            "fluent-set-end-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M18 3C18.5128 3 18.9355 3.38604 18.9933 3.88338L19 4V20C19 20.5523 18.5523 21 18 21C17.4872 21 17.0645 20.614 17.0067 20.1166L17 20V4C17 3.44772 17.4477 3 18 3ZM5.29289 3.29289C5.65338 2.93241 6.22061 2.90468 6.6129 3.2097L6.70711 3.29289L14.7071 11.2929C15.0676 11.6534 15.0953 12.2206 14.7903 12.6129L14.7071 12.7071L6.70711 20.7071C6.31658 21.0976 5.68342 21.0976 5.29289 20.7071C4.93241 20.3466 4.90468 19.7794 5.2097 19.3871L5.29289 19.2929L12.5858 12L5.29289 4.70711C4.90237 4.31658 4.90237 3.68342 5.29289 3.29289Z"/></svg>"##,
        ),
        (
            "fluent-undo-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M6.90735 6.6796L9.64108 3.95091C12.2423 1.3497 16.4597 1.3497 19.0609 3.95091C21.6621 6.55213 21.6621 10.7695 19.0609 13.3708L10.7225 21.7078C10.3319 22.0982 9.69877 22.098 9.30825 21.7075C8.91772 21.317 8.91789 20.6838 9.30848 20.2933L17.6467 11.9565C19.4669 10.1364 19.4669 7.1853 17.6467 5.36513C15.8834 3.60184 13.0588 3.54674 11.2286 5.20041L11.0546 5.36578L7.414 8.999L12 8.99954C12.5128 8.99954 12.9355 9.38558 12.9933 9.88291L13 9.99954C13 10.5124 12.614 10.935 12.1166 10.9928L12 10.9995L4.94043 10.9978L4.84501 10.9876L4.73315 10.9635L4.60163 10.9171L4.51971 10.8769L4.41781 10.8127C4.37406 10.7814 4.33212 10.7459 4.29267 10.7064L4.20096 10.601L4.12658 10.487L4.08093 10.3943L4.0425 10.2886L4.027 10.2313L4.01127 10.1497L4.00394 10.0885L4 9.99954V3.00235C4 2.45007 4.44772 2.00235 5 2.00235C5.51284 2.00235 5.93551 2.38839 5.99327 2.88573L6 3.00235V7.586L9.64108 3.95091L6.90735 6.6796Z"/></svg>"##,
        ),
        (
            "fluent-replay-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none"><path fill="#2e3436" d="M19 12C19 8.13401 15.866 5 12 5C10.68 5 9.4458 5.36484 8.39202 6H9C9.55228 6 10 6.44772 10 7C10 7.55228 9.55228 8 9 8H6C5.44772 8 5 7.55228 5 7C5 6 5 5 5 4C5 3.44772 5.44772 3 6 3C6.55228 3 7 3.44772 7 4V4.51575C8.42985 3.5588 10.15 3 12 3C16.9706 3 21 7.02944 21 12C21 16.9706 16.9706 21 12 21C7.02944 21 3 16.9706 3 12C3 11.6199 3.02362 11.2448 3.06958 10.8763C3.13792 10.3282 3.63759 9.93935 4.18563 10.0077C4.73367 10.076 5.12255 10.5757 5.05421 11.1237C5.01846 11.4104 5 11.7028 5 12C5 15.866 8.13401 19 12 19C15.866 19 19 15.866 19 12Z"/></svg>"##,
        ),
    ];
    for (name, svg) in icons {
        let _ = std::fs::write(actions_dir.join(name), svg);
    }
    let _ = std::fs::write(apps_dir.join(format!("{APP_ID}.png")), YOTSUBA_ICON_BYTES);

    // Also register icon + .desktop entry in XDG data dir so Wayland docks/launchers
    // display the official logo for the running app and launcher entry.
    let user_data = glib::user_data_dir();
    let user_icons = user_data.join("icons/hicolor/256x256/apps");
    if std::fs::create_dir_all(&user_icons).is_ok() {
        let _ = std::fs::write(user_icons.join(format!("{APP_ID}.png")), YOTSUBA_ICON_BYTES);
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe_str = exe.to_string_lossy();
        if !exe_str.contains("/deps/") {
            let user_apps = user_data.join("applications");
            if std::fs::create_dir_all(&user_apps).is_ok() {
                let desktop = format!(
                    "[Desktop Entry]\nType=Application\nName=Yotsuba\nComment=WebM Converter For Bakas!\nExec=\"{exe_str}\"\nIcon={APP_ID}\nTerminal=false\nCategories=AudioVideo;Video;AudioVideoEditing;\nStartupWMClass={APP_ID}\n"
                );
                let _ = std::fs::write(user_apps.join(format!("{APP_ID}.desktop")), desktop);
            }
        }
    }

    if let Some(display) = gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        theme.add_search_path(&base);
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

pub fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(
        "
        .preview-frame {
            border-radius: 12px;
            background-color: alpha(#000000, 0.90);
        }
        .player-card {
            background-color: alpha(@window_fg_color, 0.06);
            border-radius: 14px;
            padding: 10px 14px 8px 14px;
        }
        .media-bar button {
            min-width: 30px;
            min-height: 30px;
            border-radius: 9999px;
            padding: 3px;
            transition: background-color 150ms ease;
        }
        .media-bar button.flat:hover {
            background-color: alpha(@window_fg_color, 0.12);
        }
        .media-bar button.flat:active {
            background-color: alpha(@window_fg_color, 0.22);
        }
        row.combo popover listview row:selected {
            background-color: alpha(@accent_bg_color, 0.22);
            border-radius: 6px;
        }
        .slim-progress trough,
        .slim-progress progress {
            min-height: 5px;
            border-radius: 9999px;
        }
        .bottom-bar {
            padding: 6px 16px 14px 16px;
        }
        .timeline-scale trough highlight {
            background-color: transparent;
        }
        .timeline-scale slider {
            background: transparent;
            border: none;
            box-shadow: none;
        }
        ",
    );
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}
