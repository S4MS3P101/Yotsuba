mod encoder;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use libadwaita as adw;

use encoder::{
    calculate_bitrates, extract_frame_jpeg, probe_media, run_encode, stream_preview_frames,
    CropRect, EncodeOptions, EncodeProgress, MaxResolution, MediaInfo, OutputCodec,
};

const APP_ID: &str = "io.github.yotsuba.Converter";
const YOTSUBA_ICON_BYTES: &[u8] = include_bytes!("../assets/yotsuba-icon.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    None,
    Move,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    NewRect,
}

struct CropState {
    enabled: bool,
    norm: (f64, f64, f64, f64),
    drag_mode: DragMode,
    drag_start_img: (f64, f64),
    drag_orig_norm: (f64, f64, f64, f64),
    surface: Option<cairo::ImageSurface>,
    frame_size: (i32, i32),
}

impl Default for CropState {
    fn default() -> Self {
        Self {
            enabled: false,
            norm: (0.0, 0.0, 1.0, 1.0),
            drag_mode: DragMode::None,
            drag_start_img: (0.0, 0.0),
            drag_orig_norm: (0.0, 0.0, 1.0, 1.0),
            surface: None,
            frame_size: (0, 0),
        }
    }
}

struct AppState {
    input_path: Option<PathBuf>,
    output_path: Option<PathBuf>,
    last_output_path: Option<PathBuf>,
    media_info: Option<MediaInfo>,
    is_encoding: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    crop: CropState,
    preview_time: f64,
    suppress_trim_sync: bool,
    frame_in_flight: bool,
    pending_preview_ts: Option<f64>,
    is_playing_preview: bool,
    preview_stop_flag: Option<Arc<AtomicBool>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            input_path: None,
            output_path: None,
            last_output_path: None,
            media_info: None,
            is_encoding: false,
            cancel_flag: None,
            crop: CropState::default(),
            preview_time: 0.0,
            suppress_trim_sync: false,
            frame_in_flight: false,
            pending_preview_ts: None,
            is_playing_preview: false,
            preview_stop_flag: None,
        }
    }
}

fn main() -> glib::ExitCode {
    if std::env::var_os("GSK_RENDERER").is_none() {
        // SAFETY: Called on the main thread before any worker threads or GTK initialization.
        unsafe { std::env::set_var("GSK_RENDERER", "gl") };
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_ui);
    app.run()
}

fn install_custom_icons() {
    let base = std::env::temp_dir().join("yotsuba_webm_converter_icons");
    let actions_dir = base.join("hicolor/scalable/actions");
    let apps_dir = base.join("hicolor/256x256/apps");
    let _ = std::fs::create_dir_all(&actions_dir);
    let _ = std::fs::create_dir_all(&apps_dir);

    let icons: &[(&str, &str)] = &[
        (
            "crop-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M17 15h2V7c0-1.1-.9-2-2-2H9v2h8v8zM7 17V1H5v4H1v2h4v10c0 1.1.9 2 2 2h10v4h2v-4h4v-2H7z"/></svg>"##,
        ),
        (
            "mediainfo-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18c-4.41 0-8-3.59-8-8s3.59-8 8-8 8 3.59 8 8-3.59 8-8 8z"/><circle fill="#2e3436" cx="12" cy="8" r="1.15"/><rect fill="#2e3436" x="11" y="10.8" width="2" height="6.2" rx="1"/></svg>"##,
        ),
        (
            "ms-play-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M8 5v14l11-7z"/></svg>"##,
        ),
        (
            "ms-pause-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M6 19h4V5H6v14zm8-14v14h4V5h-4z"/></svg>"##,
        ),
        (
            "ms-skip-prev-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M6 6h2v12H6zm3.5 6l8.5 6V6z"/></svg>"##,
        ),
        (
            "ms-skip-next-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M6 18l8.5-6L6 6v12zM16 6v12h2V6h-2z"/></svg>"##,
        ),
        (
            "ms-prev-frame-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M15.41 7.41L14 6l-6 6 6 6 1.41-1.41L10.83 12z"/></svg>"##,
        ),
        (
            "ms-next-frame-symbolic.svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="#2e3436" d="M10 6L8.59 7.41 13.17 12l-4.58 4.59L10 18l6-6z"/></svg>"##,
        ),
    ];
    for (name, svg) in icons {
        let _ = std::fs::write(actions_dir.join(name), svg);
    }
    let _ = std::fs::write(apps_dir.join(format!("{APP_ID}.png")), YOTSUBA_ICON_BYTES);

    if let Some(display) = gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        theme.add_search_path(&base);
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

fn load_css() {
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
            min-width: 34px;
            min-height: 34px;
            border-radius: 9999px;
            padding: 4px;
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

fn build_ui(app: &adw::Application) {
    load_css();
    install_custom_icons();
    let state = Rc::new(RefCell::new(AppState::default()));

    let toast_overlay = adw::ToastOverlay::new();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Yotsuba")
        .default_width(980)
        .default_height(700)
        .content(&toast_overlay)
        .build();

    let root_stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();
    toast_overlay.set_child(Some(&root_stack));

    // Hamburger menu model (shared by empty & workspace headers)
    let menu_model = gio::Menu::new();
    menu_model.append(Some("Open Video…"), Some("win.open"));
    let app_section = gio::Menu::new();
    app_section.append(Some("About Yotsuba"), Some("win.about"));
    app_section.append(Some("Quit"), Some("win.quit"));
    menu_model.append_section(None, &app_section);

    // =========================================================
    // 1. EMPTY STATE (Constrict-inspired AdwStatusPage)
    // =========================================================
    let empty_toolbar = adw::ToolbarView::new();
    let empty_header = adw::HeaderBar::new();
    empty_header.add_css_class("flat");
    let empty_menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu_model)
        .primary(true)
        .tooltip_text("Main Menu")
        .build();
    empty_header.pack_end(&empty_menu_btn);
    empty_toolbar.add_top_bar(&empty_header);

    let empty_choose_btn = gtk::Button::builder()
        .label("Choose Video…")
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action", "pill"])
        .build();

    let logo_texture = gdk::Texture::from_bytes(&glib::Bytes::from_static(YOTSUBA_ICON_BYTES)).ok();

    let status_page = if let Some(ref tex) = logo_texture {
        adw::StatusPage::builder()
            .paintable(tex)
            .title("Yotsuba")
            .description("GTK WebM Converter — craft crisp, size-limited clips")
            .child(&empty_choose_btn)
            .build()
    } else {
        adw::StatusPage::builder()
            .icon_name(APP_ID)
            .title("Yotsuba")
            .description("GTK WebM Converter — craft crisp, size-limited clips")
            .child(&empty_choose_btn)
            .build()
    };
    empty_toolbar.set_content(Some(&status_page));
    root_stack.add_named(&empty_toolbar, Some("empty"));

    // =========================================================
    // 2. WORKSPACE (Constrict-inspired AdwOverlaySplitView)
    // =========================================================
    let split_view = adw::OverlaySplitView::builder()
        .min_sidebar_width(280.0)
        .max_sidebar_width(320.0)
        .sidebar_width_fraction(0.32)
        .show_sidebar(true)
        .build();

    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        680.0,
        adw::LengthUnit::Sp,
    ));
    breakpoint.add_setter(&split_view, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(breakpoint);

    // --- Sidebar: Settings ---
    let sidebar_toolbar = adw::ToolbarView::new();
    let sidebar_header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .title_widget(&adw::WindowTitle::new("Settings", ""))
        .build();
    sidebar_toolbar.add_top_bar(&sidebar_header);

    let sidebar_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let prefs_page = adw::PreferencesPage::new();

    // Group: Output
    let target_group = adw::PreferencesGroup::builder()
        .title("Output")
        .build();

    let size_adj = gtk::Adjustment::new(4.0, 0.5, 100.0, 0.5, 1.0, 0.0);
    let size_row = adw::SpinRow::builder()
        .title("File Size Limit (MB)")
        .subtitle("Keep output under this size")
        .adjustment(&size_adj)
        .digits(1)
        .build();
    target_group.add(&size_row);

    let codec_strings: Vec<&str> = OutputCodec::all().iter().map(|c| c.label()).collect();
    let codec_model = gtk::StringList::new(&codec_strings);
    let codec_action_row = adw::ActionRow::builder()
        .title("Video Format")
        .build();
    let codec_row = gtk::DropDown::builder()
        .model(&codec_model)
        .selected(1) // VP9 default
        .valign(gtk::Align::Center)
        .build();
    codec_action_row.add_suffix(&codec_row);
    codec_action_row.set_activatable_widget(Some(&codec_row));
    target_group.add(&codec_action_row);

    let res_strings: Vec<&str> = MaxResolution::all().iter().map(|r| r.label()).collect();
    let res_model = gtk::StringList::new(&res_strings);
    let res_action_row = adw::ActionRow::builder()
        .title("Resolution")
        .build();
    let res_row = gtk::DropDown::builder()
        .model(&res_model)
        .selected(0)
        .valign(gtk::Align::Center)
        .build();
    res_action_row.add_suffix(&res_row);
    res_action_row.set_activatable_widget(Some(&res_row));
    target_group.add(&res_action_row);

    let output_row = adw::ActionRow::builder()
        .title("Save As")
        .subtitle("Auto-generated")
        .subtitle_lines(1)
        .build();
    let save_as_btn = gtk::Button::builder()
        .icon_name("document-save-as-symbolic")
        .tooltip_text("Choose output file")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    output_row.add_suffix(&save_as_btn);
    output_row.set_activatable_widget(Some(&save_as_btn));
    target_group.add(&output_row);

    prefs_page.add(&target_group);

    // Group: Audio & Subtitles
    let streams_group = adw::PreferencesGroup::builder()
        .title("Audio &amp; Subtitles")
        .build();

    let audio_row = adw::SwitchRow::builder()
        .title("Keep Audio")
        .subtitle("Include the original audio track")
        .active(true)
        .build();
    streams_group.add(&audio_row);

    let subtitle_row = adw::SwitchRow::builder()
        .title("Burn Subtitles")
        .subtitle("Hardcode embedded subtitles into video")
        .active(false)
        .build();
    streams_group.add(&subtitle_row);

    prefs_page.add(&streams_group);

    // Group: Quality
    let quality_group = adw::PreferencesGroup::builder()
        .title("Quality")
        .build();

    let two_pass_row = adw::SwitchRow::builder()
        .title("Two-Pass Encoding")
        .subtitle("Better quality for a strict file size")
        .active(true)
        .build();
    quality_group.add(&two_pass_row);

    let extra_quality_row = adw::SwitchRow::builder()
        .title("High Quality Mode")
        .subtitle("Slower encoding with sharper detail")
        .active(true)
        .build();
    quality_group.add(&extra_quality_row);

    prefs_page.add(&quality_group);

    // Group: Summary
    let trim_group = adw::PreferencesGroup::builder()
        .title("Summary")
        .build();

    let start_adj = gtk::Adjustment::new(0.0, 0.0, 36000.0, 0.1, 1.0, 0.0);
    let start_row = adw::SpinRow::builder()
        .title("Start (s)")
        .adjustment(&start_adj)
        .digits(1)
        .build();
    trim_group.add(&start_row);

    let end_adj = gtk::Adjustment::new(0.0, 0.1, 36000.0, 0.1, 1.0, 0.0);
    let end_row = adw::SpinRow::builder()
        .title("End (s)")
        .adjustment(&end_adj)
        .digits(1)
        .build();
    trim_group.add(&end_row);

    let bitrate_row = adw::ActionRow::builder()
        .title("Estimated Bitrate")
        .subtitle("Choose a video to calculate")
        .build();
    trim_group.add(&bitrate_row);

    prefs_page.add(&trim_group);

    sidebar_scroll.set_child(Some(&prefs_page));
    sidebar_toolbar.set_content(Some(&sidebar_scroll));
    split_view.set_sidebar(Some(&sidebar_toolbar));

    // --- Main Content: Preview, Crop, Timeline & Convert ---
    let content_toolbar = adw::ToolbarView::new();
    let content_title = gtk::Label::builder()
        .label("Yotsuba")
        .css_classes(["title"])
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .max_width_chars(32)
        .single_line_mode(true)
        .build();
    let content_header = adw::HeaderBar::builder()
        .title_widget(&content_title)
        .build();

    let sidebar_toggle = gtk::ToggleButton::builder()
        .icon_name("sidebar-show-symbolic")
        .tooltip_text("Toggle Settings Sidebar")
        .active(true)
        .build();
    sidebar_toggle
        .bind_property("active", &split_view, "show-sidebar")
        .bidirectional()
        .sync_create()
        .build();

    let open_btn = gtk::Button::builder()
        .icon_name("document-open-symbolic")
        .tooltip_text("Open Another Video")
        .build();
    let menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu_model)
        .primary(true)
        .tooltip_text("Main Menu")
        .build();

    content_header.pack_start(&sidebar_toggle);
    content_header.pack_start(&open_btn);
    content_header.pack_end(&menu_btn);
    content_toolbar.add_top_bar(&content_header);

    let main_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(14)
        .margin_bottom(8)
        .margin_start(16)
        .margin_end(16)
        .build();

    let crop_area = gtk::DrawingArea::builder()
        .vexpand(true)
        .hexpand(true)
        .content_height(240)
        .overflow(gtk::Overflow::Hidden)
        .build();
    crop_area.add_css_class("preview-frame");
    crop_area.add_css_class("card");
    main_box.append(&crop_area);

    // Crop info + reset icon (only visible when crop mode is enabled)
    let crop_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .margin_top(2)
        .visible(false)
        .build();
    let crop_label = gtk::Label::builder()
        .label("Crop: Full Frame")
        .halign(gtk::Align::Start)
        .hexpand(true)
        .css_classes(["caption", "dim-label"])
        .build();
    let reset_crop_btn = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Reset Crop")
        .css_classes(["flat", "circular"])
        .build();
    crop_bar.append(&crop_label);
    crop_bar.append(&reset_crop_btn);
    main_box.append(&crop_bar);

    // Gapless-style rounded player card containing transport controls + timeline
    let player_card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["player-card"])
        .build();

    let controls_row = gtk::CenterBox::builder()
        .css_classes(["media-bar"])
        .build();

    let center_controls = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();

    let play_trim_btn = gtk::Button::builder()
        .icon_name("media-playback-start-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("Play or pause preview")
        .build();

    let jump_start_btn = gtk::Button::builder()
        .icon_name("media-skip-backward-symbolic")
        .tooltip_text("Go to start")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let step_back_1f_btn = gtk::Button::builder()
        .icon_name("pan-start-symbolic")
        .tooltip_text("Back 1 frame")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let step_fwd_1f_btn = gtk::Button::builder()
        .icon_name("pan-end-symbolic")
        .tooltip_text("Forward 1 frame")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let jump_end_btn = gtk::Button::builder()
        .icon_name("media-skip-forward-symbolic")
        .tooltip_text("Go to end")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();

    let set_start_btn = gtk::Button::builder()
        .icon_name("go-first-symbolic")
        .tooltip_text("Set Trim Start Here")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let set_end_btn = gtk::Button::builder()
        .icon_name("go-last-symbolic")
        .tooltip_text("Set Trim End Here")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let reset_trim_btn = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Reset Trim")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();

    let end_controls = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();

    let crop_toggle_btn = gtk::ToggleButton::builder()
        .icon_name("crop-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("Crop frame")
        .build();

    let mediainfo_btn = gtk::Button::builder()
        .icon_name("mediainfo-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("Video details")
        .build();

    end_controls.append(&crop_toggle_btn);
    end_controls.append(&mediainfo_btn);

    center_controls.append(&set_start_btn);
    center_controls.append(&jump_start_btn);
    center_controls.append(&step_back_1f_btn);
    center_controls.append(&play_trim_btn);
    center_controls.append(&step_fwd_1f_btn);
    center_controls.append(&jump_end_btn);
    center_controls.append(&set_end_btn);
    center_controls.append(&reset_trim_btn);

    controls_row.set_center_widget(Some(&center_controls));
    controls_row.set_end_widget(Some(&end_controls));

    // Scrubber with triangle Start/End markers & Start..Playhead blue progress
    let scrub_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .build();
    let scrub_overlay = gtk::Overlay::new();
    let scrub_adj = gtk::Adjustment::new(0.0, 0.0, 1.0, 0.1, 1.0, 0.0);
    let scrub_scale = gtk::Scale::builder()
        .orientation(gtk::Orientation::Horizontal)
        .adjustment(&scrub_adj)
        .hexpand(true)
        .draw_value(false)
        .css_classes(["timeline-scale"])
        .build();
    let timeline_overlay = gtk::DrawingArea::builder()
        .can_target(false)
        .hexpand(true)
        .vexpand(true)
        .build();
    scrub_overlay.set_child(Some(&scrub_scale));
    scrub_overlay.add_overlay(&timeline_overlay);

    let time_label = gtk::Label::builder()
        .label("0.00s / 0.0s")
        .css_classes(["caption", "numeric", "dim-label"])
        .halign(gtk::Align::End)
        .build();
    scrub_box.append(&scrub_overlay);
    scrub_box.append(&time_label);

    player_card.append(&controls_row);
    player_card.append(&scrub_box);
    main_box.append(&player_card);

    content_toolbar.set_content(Some(&main_box));

    // Native ToolbarView bottom bar for progress, trim & actions
    let bottom_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["bottom-bar"])
        .build();

    let progress_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .visible(false)
        .build();
    let status_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .build();
    let status_label = gtk::Label::builder()
        .label("Ready")
        .halign(gtk::Align::Start)
        .hexpand(true)
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["dim-label", "caption"])
        .build();
    let status_scroll = gtk::ScrolledWindow::builder()
        .child(&status_label)
        .hexpand(true)
        .propagate_natural_height(true)
        .max_content_height(72)
        .build();
    let copy_error_btn = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text("Copy error log")
        .valign(gtk::Align::Start)
        .css_classes(["flat", "circular"])
        .visible(false)
        .build();
    status_row.append(&status_scroll);
    status_row.append(&copy_error_btn);

    let progress_bar = gtk::ProgressBar::builder()
        .show_text(false)
        .fraction(0.0)
        .css_classes(["slim-progress"])
        .build();
    progress_box.append(&status_row);
    progress_box.append(&progress_bar);
    bottom_bar.append(&progress_box);

    let action_row = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();

    let preview_pill_content = adw::ButtonContent::builder()
        .icon_name("media-playback-start-symbolic")
        .label("Preview")
        .build();
    let preview_pill_btn = gtk::Button::builder()
        .child(&preview_pill_content)
        .css_classes(["pill"])
        .valign(gtk::Align::Center)
        .tooltip_text("Preview trimmed & cropped output")
        .build();

    let action_spacer = gtk::Box::builder().hexpand(true).build();

    let end_action_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .valign(gtk::Align::Center)
        .build();

    let view_output_content = adw::ButtonContent::builder()
        .icon_name("video-x-generic-symbolic")
        .label("View Output")
        .build();
    let view_output_btn = gtk::Button::builder()
        .child(&view_output_content)
        .css_classes(["pill"])
        .tooltip_text("Open encoded video in media player")
        .visible(false)
        .build();

    let convert_btn = gtk::Button::builder()
        .label("Convert")
        .css_classes(["suggested-action", "pill"])
        .sensitive(false)
        .build();
    let cancel_btn = gtk::Button::builder()
        .label("Cancel")
        .css_classes(["destructive-action", "pill"])
        .visible(false)
        .build();

    end_action_box.append(&view_output_btn);
    end_action_box.append(&cancel_btn);
    end_action_box.append(&convert_btn);

    action_row.append(&preview_pill_btn);
    action_row.append(&action_spacer);
    action_row.append(&end_action_box);
    bottom_bar.append(&action_row);

    content_toolbar.add_bottom_bar(&bottom_bar);
    split_view.set_content(Some(&content_toolbar));
    root_stack.add_named(&split_view, Some("workspace"));
    root_stack.set_visible_child_name("empty");

    // Helper: compute crop rectangle in original video pixels
    let compute_crop_rect = |st: &AppState| -> Option<CropRect> {
        if !st.crop.enabled {
            return None;
        }
        let info = st.media_info.as_ref()?;
        let (x0, y0, x1, y1) = st.crop.norm;
        if x0 <= 0.005 && y0 <= 0.005 && x1 >= 0.995 && y1 >= 0.995 {
            return None;
        }
        let x = ((x0 * info.width as f64).round() as u32).min(info.width.saturating_sub(2));
        let y = ((y0 * info.height as f64).round() as u32).min(info.height.saturating_sub(2));
        let w = (((x1 - x0) * info.width as f64).round() as u32)
            .max(16)
            .min(info.width - x);
        let h = (((y1 - y0) * info.height as f64).round() as u32)
            .max(16)
            .min(info.height - y);
        Some(CropRect {
            x: (x / 2) * 2,
            y: (y / 2) * 2,
            width: ((w / 2) * 2).max(16),
            height: ((h / 2) * 2).max(16),
        })
    };

    // Helper: refresh crop label
    let refresh_crop_label = {
        let state = state.clone();
        let crop_label = crop_label.clone();
        move || {
            let st = state.borrow();
            if let Some(ref info) = st.media_info {
                if let Some(c) = compute_crop_rect(&st) {
                    crop_label.set_label(&format!(
                        "Crop: {}×{} at ({}, {})",
                        c.width, c.height, c.x, c.y
                    ));
                } else {
                    crop_label.set_label(&format!(
                        "Crop: Full Frame ({}×{})",
                        info.width, info.height
                    ));
                }
            }
        }
    };

    // Helper: load a preview frame at `ts` asynchronously (coalesced)
    let request_preview_frame = {
        let state = state.clone();
        let crop_area = crop_area.clone();
        move |ts: f64| {
            start_frame_fetch(state.clone(), crop_area.clone(), ts);
        }
    };

    // Draw function for interactive crop canvas (and trimmed preview playback)
    {
        let state = state.clone();
        crop_area.set_draw_func(move |_area, cr, width, height| {
            let w = width as f64;
            let h = height as f64;

            cr.set_source_rgb(0.08, 0.08, 0.1);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();

            let st = state.borrow();
            let Some(ref surface) = st.crop.surface else {
                return;
            };
            let (fw, fh) = st.crop.frame_size;
            if fw <= 0 || fh <= 0 {
                return;
            }

            let rect = fit_rect(w, h, fw as f64, fh as f64);

            cr.save().ok();
            cr.translate(rect.0, rect.1);
            cr.scale(rect.2 / fw as f64, rect.3 / fh as f64);
            let _ = cr.set_source_surface(surface, 0.0, 0.0);
            let _ = cr.paint();
            cr.restore().ok();

            if st.is_playing_preview || !st.crop.enabled {
                return;
            }

            let (nx0, ny0, nx1, ny1) = st.crop.norm;
            let cx0 = rect.0 + nx0 * rect.2;
            let cy0 = rect.1 + ny0 * rect.3;
            let cx1 = rect.0 + nx1 * rect.2;
            let cy1 = rect.1 + ny1 * rect.3;
            let cw = cx1 - cx0;
            let ch = cy1 - cy0;

            cr.set_source_rgba(0.0, 0.0, 0.0, 0.50);
            cr.rectangle(rect.0, rect.1, rect.2, cy0 - rect.1);
            cr.rectangle(rect.0, cy1, rect.2, (rect.1 + rect.3) - cy1);
            cr.rectangle(rect.0, cy0, cx0 - rect.0, ch);
            cr.rectangle(cx1, cy0, (rect.0 + rect.2) - cx1, ch);
            let _ = cr.fill();

            cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
            cr.set_line_width(1.0);
            for i in 1..=2 {
                let f = i as f64 / 3.0;
                cr.move_to(cx0 + cw * f, cy0);
                cr.line_to(cx0 + cw * f, cy1);
                cr.move_to(cx0, cy0 + ch * f);
                cr.line_to(cx1, cy0 + ch * f);
            }
            let _ = cr.stroke();

            cr.set_source_rgba(0.208, 0.518, 0.894, 0.95);
            cr.set_line_width(2.0);
            cr.rectangle(cx0, cy0, cw, ch);
            let _ = cr.stroke();

            let r = 5.5;
            for (hx, hy) in [(cx0, cy0), (cx1, cy0), (cx0, cy1), (cx1, cy1)] {
                cr.arc(hx, hy, r, 0.0, std::f64::consts::TAU);
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.208, 0.518, 0.894, 1.0);
                cr.set_line_width(1.75);
                let _ = cr.stroke();
            }
        });
    }

    // GestureDrag for interactive crop
    let crop_drag = gtk::GestureDrag::new();
    {
        let state = state.clone();
        let crop_area = crop_area.clone();
        crop_drag.connect_drag_begin(move |_g, sx, sy| {
            let w = crop_area.width() as f64;
            let h = crop_area.height() as f64;
            let mut st = state.borrow_mut();
            if st.is_playing_preview || !st.crop.enabled {
                return;
            }
            let (fw, fh) = st.crop.frame_size;
            if fw <= 0 || fh <= 0 {
                return;
            }
            let rect = fit_rect(w, h, fw as f64, fh as f64);
            let ix = ((sx - rect.0) / rect.2).clamp(0.0, 1.0);
            let iy = ((sy - rect.1) / rect.3).clamp(0.0, 1.0);

            let (nx0, ny0, nx1, ny1) = st.crop.norm;
            let cx0 = rect.0 + nx0 * rect.2;
            let cy0 = rect.1 + ny0 * rect.3;
            let cx1 = rect.0 + nx1 * rect.2;
            let cy1 = rect.1 + ny1 * rect.3;

            let hit = 16.0;
            let near = |px: f64, py: f64| (sx - px).abs() <= hit && (sy - py).abs() <= hit;

            let mode = if near(cx0, cy0) {
                DragMode::TopLeft
            } else if near(cx1, cy0) {
                DragMode::TopRight
            } else if near(cx0, cy1) {
                DragMode::BottomLeft
            } else if near(cx1, cy1) {
                DragMode::BottomRight
            } else if sx >= cx0 && sx <= cx1 && sy >= cy0 && sy <= cy1 {
                DragMode::Move
            } else {
                DragMode::NewRect
            };

            st.crop.drag_mode = mode;
            st.crop.drag_start_img = (ix, iy);
            st.crop.drag_orig_norm = st.crop.norm;
        });
    }
    {
        let state = state.clone();
        let crop_area = crop_area.clone();
        let refresh_crop_label = refresh_crop_label.clone();
        crop_drag.connect_drag_update(move |g, ox, oy| {
            let Some((sx, sy)) = g.start_point() else {
                return;
            };
            let w = crop_area.width() as f64;
            let h = crop_area.height() as f64;
            {
                let mut st = state.borrow_mut();
                let (fw, fh) = st.crop.frame_size;
                if fw <= 0 || fh <= 0 || st.crop.drag_mode == DragMode::None {
                    return;
                }
                let rect = fit_rect(w, h, fw as f64, fh as f64);
                let cur_x = ((sx + ox - rect.0) / rect.2).clamp(0.0, 1.0);
                let cur_y = ((sy + oy - rect.1) / rect.3).clamp(0.0, 1.0);
                let (dx, dy) = (
                    cur_x - st.crop.drag_start_img.0,
                    cur_y - st.crop.drag_start_img.1,
                );
                let (ox0, oy0, ox1, oy1) = st.crop.drag_orig_norm;
                let min_span = 0.05;

                match st.crop.drag_mode {
                    DragMode::Move => {
                        let bw = ox1 - ox0;
                        let bh = oy1 - oy0;
                        let nx0 = (ox0 + dx).clamp(0.0, 1.0 - bw);
                        let ny0 = (oy0 + dy).clamp(0.0, 1.0 - bh);
                        st.crop.norm = (nx0, ny0, nx0 + bw, ny0 + bh);
                    }
                    DragMode::TopLeft => {
                        st.crop.norm = (
                            cur_x.min(ox1 - min_span),
                            cur_y.min(oy1 - min_span),
                            ox1,
                            oy1,
                        );
                    }
                    DragMode::TopRight => {
                        st.crop.norm = (
                            ox0,
                            cur_y.min(oy1 - min_span),
                            cur_x.max(ox0 + min_span),
                            oy1,
                        );
                    }
                    DragMode::BottomLeft => {
                        st.crop.norm = (
                            cur_x.min(ox1 - min_span),
                            oy0,
                            ox1,
                            cur_y.max(oy0 + min_span),
                        );
                    }
                    DragMode::BottomRight => {
                        st.crop.norm = (
                            ox0,
                            oy0,
                            cur_x.max(ox0 + min_span),
                            cur_y.max(oy0 + min_span),
                        );
                    }
                    DragMode::NewRect => {
                        let (sx0, sy0) = st.crop.drag_start_img;
                        let nx0 = sx0.min(cur_x);
                        let ny0 = sy0.min(cur_y);
                        let nx1 = sx0.max(cur_x).max(nx0 + min_span).min(1.0);
                        let ny1 = sy0.max(cur_y).max(ny0 + min_span).min(1.0);
                        st.crop.norm = (nx0, ny0, nx1, ny1);
                    }
                    DragMode::None => {}
                }
            }
            crop_area.queue_draw();
            refresh_crop_label();
        });
    }
    {
        let state = state.clone();
        crop_drag.connect_drag_end(move |_, _, _| {
            state.borrow_mut().crop.drag_mode = DragMode::None;
        });
    }
    crop_area.add_controller(crop_drag);

    // Draw Adobe-style In/Out flag markers & [Start .. Playhead] blue progress on the timeline
    {
        let state = state.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        timeline_overlay.set_draw_func(move |_area, cr, width, height| {
            let st = state.borrow();
            let Some(ref info) = st.media_info else {
                return;
            };
            let w = width as f64;
            let h = height as f64;
            let pad = 11.0;
            let usable = (w - pad * 2.0).max(1.0);
            let dur = info.duration_secs.max(0.1);

            let s_val = start_row.value().clamp(0.0, dur);
            let e_val = end_row.value().clamp(s_val, dur);
            let p_val = st.preview_time.clamp(0.0, dur);

            let sx = pad + (s_val / dur) * usable;
            let ex = pad + (e_val / dur) * usable;
            let px = pad + (p_val.clamp(s_val, e_val) / dur) * usable;
            let mid_y = h * 0.5;

            // Selected [Start .. End] subtle range highlight
            cr.set_source_rgba(0.208, 0.518, 0.894, 0.28);
            cr.rectangle(sx, mid_y - 2.0, (ex - sx).max(0.0), 4.0);
            let _ = cr.fill();

            // Blue progress only from Start to current playhead (clamped within [Start, End])
            if px > sx {
                cr.set_source_rgba(0.208, 0.518, 0.894, 0.92);
                cr.rectangle(sx, mid_y - 2.0, px - sx, 4.0);
                let _ = cr.fill();
            }

            // Crisp downward triangle markers (▼) shown only when trimmed
            let draw_triangle_marker = |x: f64| {
                let tip_y = mid_y - 3.5;
                let top_y = (tip_y - 6.0).max(1.0);
                let half_w = 4.5;
                cr.move_to(x - half_w, top_y);
                cr.line_to(x + half_w, top_y);
                cr.line_to(x, tip_y);
                cr.close_path();
                cr.set_source_rgba(0.208, 0.518, 0.894, 1.0);
                let _ = cr.fill();
            };

            if s_val > 0.05 {
                draw_triangle_marker(sx);
            }
            if e_val < dur - 0.05 {
                draw_triangle_marker(ex);
            }

            // Solid playhead circle drawn on top of the bar
            let knob_x = pad + (p_val / dur) * usable;
            cr.arc(knob_x, mid_y, 8.5, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(0.95, 0.95, 0.95);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.28);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        });
    }

    // Helper to refresh bitrate estimate, output filename, and timeline markers
    let refresh_estimates = {
        let state = state.clone();
        let size_row = size_row.clone();
        let audio_row = audio_row.clone();
        let codec_row = codec_row.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        let bitrate_row = bitrate_row.clone();
        let output_row = output_row.clone();
        let timeline_overlay = timeline_overlay.clone();

        move || {
            let mut st = state.borrow_mut();
            let codec = OutputCodec::all()
                .get(codec_row.selected() as usize)
                .copied()
                .unwrap_or(OutputCodec::WebmVp9);

            if let Some(ref mut out) = st.output_path {
                out.set_extension(codec.extension());
                if let Some(name) = out.file_name().and_then(|s| s.to_str()) {
                    output_row.set_subtitle(&shorten_filename(name, 26));
                }
            }

            if let Some(ref info) = st.media_info {
                let start = start_row.value().max(0.0);
                let end = end_row.value().min(info.duration_secs);
                let dur = (end - start).max(0.5);
                let with_audio = audio_row.is_active() && info.has_audio;
                let (v_bps, a_bps) = calculate_bitrates(size_row.value(), dur, with_audio);
                if with_audio {
                    bitrate_row.set_subtitle(&format!(
                        "~{} kbps video + {} kbps audio ({:.1}s)",
                        v_bps / 1000,
                        a_bps / 1000,
                        dur
                    ));
                } else {
                    bitrate_row.set_subtitle(&format!(
                        "~{} kbps video (no audio, {:.1}s)",
                        v_bps / 1000,
                        dur
                    ));
                }
            } else {
                bitrate_row.set_subtitle("Waiting for video...");
            }
            timeline_overlay.queue_draw();
        }
    };

    // Helper to load a selected input file
    let load_input_file = {
        let state = state.clone();
        let root_stack = root_stack.clone();
        let content_title = content_title.clone();
        let output_row = output_row.clone();
        let convert_btn = convert_btn.clone();
        let play_trim_btn = play_trim_btn.clone();
        let start_adj = start_adj.clone();
        let end_adj = end_adj.clone();
        let scrub_adj = scrub_adj.clone();
        let time_label = time_label.clone();
        let codec_row = codec_row.clone();
        let status_label = status_label.clone();
        let progress_bar = progress_bar.clone();
        let progress_box = progress_box.clone();
        let toast_overlay = toast_overlay.clone();
        let refresh_estimates = refresh_estimates.clone();
        let refresh_crop_label = refresh_crop_label.clone();
        let request_preview_frame = request_preview_frame.clone();
        let crop_toggle_btn = crop_toggle_btn.clone();
        let crop_bar = crop_bar.clone();

        move |path: PathBuf| {
            stop_preview_playback(&state, &play_trim_btn);
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown")
                .to_string();
            content_title.set_label(&shorten_filename(&fname, 34));
            content_title.set_tooltip_text(Some(&fname));
            convert_btn.set_sensitive(false);
            progress_box.set_visible(false);
            progress_bar.set_fraction(0.0);
            status_label.set_label("Ready");

            let (tx, rx) = mpsc::channel::<Result<MediaInfo, String>>();
            let probe_path = path.clone();
            std::thread::spawn(move || {
                let _ = tx.send(probe_media(&probe_path));
            });

            let state = state.clone();
            let root_stack = root_stack.clone();
            let output_row = output_row.clone();
            let convert_btn = convert_btn.clone();
            let start_adj = start_adj.clone();
            let end_adj = end_adj.clone();
            let scrub_adj = scrub_adj.clone();
            let time_label = time_label.clone();
            let codec_row = codec_row.clone();
            let toast_overlay = toast_overlay.clone();
            let refresh_estimates = refresh_estimates.clone();
            let refresh_crop_label = refresh_crop_label.clone();
            let request_preview_frame = request_preview_frame.clone();
            let crop_toggle_btn = crop_toggle_btn.clone();
            let crop_bar = crop_bar.clone();

            glib::timeout_add_local(Duration::from_millis(50), move || match rx.try_recv() {
                Ok(Ok(info)) => {
                    let codec = OutputCodec::all()
                        .get(codec_row.selected() as usize)
                        .copied()
                        .unwrap_or(OutputCodec::WebmVp9);
                    let default_out = make_default_output_path(&path, codec.extension());
                    if let Some(out_name) = default_out.file_name().and_then(|s| s.to_str()) {
                        output_row.set_subtitle(&shorten_filename(out_name, 26));
                    }

                    let preview_ts = (info.duration_secs * 0.1).min(1.0);
                    {
                        let mut st = state.borrow_mut();
                        st.suppress_trim_sync = true;
                        st.input_path = Some(path.clone());
                        st.output_path = Some(default_out);
                        st.crop = CropState::default();
                        st.preview_time = preview_ts;
                        st.media_info = Some(info.clone());
                    }

                    start_adj.set_upper(info.duration_secs);
                    start_adj.set_value(0.0);
                    end_adj.set_upper(info.duration_secs);
                    end_adj.set_value(info.duration_secs);
                    scrub_adj.set_upper(info.duration_secs);
                    scrub_adj.set_value(preview_ts);
                    time_label.set_label(&format!(
                        "{preview_ts:.2}s / {:.1}s",
                        info.duration_secs
                    ));
                    state.borrow_mut().suppress_trim_sync = false;

                    root_stack.set_visible_child_name("workspace");
                    crop_toggle_btn.set_active(false);
                    crop_bar.set_visible(false);
                    convert_btn.set_sensitive(true);
                    refresh_crop_label();
                    refresh_estimates();
                    request_preview_frame(preview_ts);
                    glib::ControlFlow::Break
                }
                Ok(Err(err)) => {
                    toast_overlay.add_toast(adw::Toast::new(&format!("Failed to read video: {err}")));
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            });
        }
    };

    // Scrubber change handler
    {
        let state = state.clone();
        let time_label = time_label.clone();
        let play_trim_btn = play_trim_btn.clone();
        let timeline_overlay = timeline_overlay.clone();
        let request_preview_frame = request_preview_frame.clone();
        scrub_scale.connect_value_changed(move |scale| {
            let ts = scale.value();
            let (dur, suppress) = {
                let mut st = state.borrow_mut();
                st.preview_time = ts;
                let dur = st
                    .media_info
                    .as_ref()
                    .map(|m| m.duration_secs)
                    .unwrap_or(0.0);
                (dur, st.suppress_trim_sync)
            };
            time_label.set_label(&format!("{ts:.2}s / {dur:.1}s"));
            timeline_overlay.queue_draw();
            if !suppress {
                stop_preview_playback(&state, &play_trim_btn);
                request_preview_frame(ts);
            }
        });
    }

    // Frame stepping & jump transport handlers
    let step_by = {
        let state = state.clone();
        let scrub_adj = scrub_adj.clone();
        let play_trim_btn = play_trim_btn.clone();
        move |delta_secs: f64| {
            stop_preview_playback(&state, &play_trim_btn);
            let (cur, dur) = {
                let st = state.borrow();
                let dur = st
                    .media_info
                    .as_ref()
                    .map(|m| m.duration_secs)
                    .unwrap_or(0.0);
                (st.preview_time, dur)
            };
            let target = (cur + delta_secs).clamp(0.0, dur);
            scrub_adj.set_value(target);
        }
    };

    {
        let step_by = step_by.clone();
        let state = state.clone();
        step_back_1f_btn.connect_clicked(move |_| {
            let fps = state
                .borrow()
                .media_info
                .as_ref()
                .map(|m| m.fps)
                .unwrap_or(30.0);
            step_by(-1.0 / fps);
        });
    }
    {
        let step_by = step_by.clone();
        let state = state.clone();
        step_fwd_1f_btn.connect_clicked(move |_| {
            let fps = state
                .borrow()
                .media_info
                .as_ref()
                .map(|m| m.fps)
                .unwrap_or(30.0);
            step_by(1.0 / fps);
        });
    }
    {
        let state = state.clone();
        let scrub_adj = scrub_adj.clone();
        let start_row = start_row.clone();
        let play_trim_btn = play_trim_btn.clone();
        jump_start_btn.connect_clicked(move |_| {
            stop_preview_playback(&state, &play_trim_btn);
            scrub_adj.set_value(start_row.value());
        });
    }
    {
        let state = state.clone();
        let scrub_adj = scrub_adj.clone();
        let end_row = end_row.clone();
        let play_trim_btn = play_trim_btn.clone();
        jump_end_btn.connect_clicked(move |_| {
            stop_preview_playback(&state, &play_trim_btn);
            scrub_adj.set_value(end_row.value());
        });
    }

    // Sync bottom Preview pill button with circular Play/Pause button
    {
        let play_trim_btn_ref = play_trim_btn.clone();
        preview_pill_btn.connect_clicked(move |_| {
            play_trim_btn_ref.emit_clicked();
        });
        let preview_pill_content = preview_pill_content.clone();
        play_trim_btn.connect_icon_name_notify(move |btn| {
            let playing = btn.icon_name().as_deref() == Some("media-playback-pause-symbolic");
            if playing {
                preview_pill_content.set_icon_name("media-playback-pause-symbolic");
                preview_pill_content.set_label("Pause");
            } else {
                preview_pill_content.set_icon_name("media-playback-start-symbolic");
                preview_pill_content.set_label("Preview");
            }
        });
    }

    // Play / Pause / Resume Trimmed & Cropped Preview
    {
        let state = state.clone();
        let play_trim_btn = play_trim_btn.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        let subtitle_row = subtitle_row.clone();
        let scrub_adj = scrub_adj.clone();
        let crop_area = crop_area.clone();
        let request_preview_frame = request_preview_frame.clone();

        let play_btn_target = play_trim_btn.clone();
        play_btn_target.connect_clicked(move |_| {
            if state.borrow().is_playing_preview {
                let ts = state.borrow().preview_time;
                stop_preview_playback(&state, &play_trim_btn);
                request_preview_frame(ts);
                return;
            }

            let (path, info, crop, cur_ts) = {
                let st = state.borrow();
                let Some(ref path) = st.input_path else {
                    return;
                };
                let Some(ref info) = st.media_info else {
                    return;
                };
                (path.clone(), info.clone(), compute_crop_rect(&st), st.preview_time)
            };

            let trim_start = start_row.value().max(0.0);
            let end_secs = end_row.value().min(info.duration_secs).max(trim_start + 0.1);
            // Resume from current playhead if inside [trim_start, end_secs - 0.15], else start at trim_start
            let play_from = if cur_ts >= trim_start && cur_ts < end_secs - 0.15 {
                cur_ts
            } else {
                trim_start
            };
            let include_subs = subtitle_row.is_active();
            let stop_flag = Arc::new(AtomicBool::new(false));
            {
                let mut st = state.borrow_mut();
                st.is_playing_preview = true;
                st.preview_stop_flag = Some(stop_flag.clone());
            }
            play_trim_btn.set_icon_name("media-playback-pause-symbolic");

            enum PreviewMsg {
                Frame(Vec<u8>, i32, i32, f64),
                Done,
            }
            let (tx, rx) = mpsc::channel::<PreviewMsg>();
            let stop_clone = stop_flag.clone();
            std::thread::spawn(move || {
                stream_preview_frames(
                    &path,
                    &info,
                    play_from,
                    end_secs,
                    crop,
                    include_subs,
                    &stop_clone,
                    |buf, w, h, ts| {
                        let _ = tx.send(PreviewMsg::Frame(buf, w, h, ts));
                    },
                );
                let _ = tx.send(PreviewMsg::Done);
            });

            let state = state.clone();
            let play_trim_btn = play_trim_btn.clone();
            let scrub_adj = scrub_adj.clone();
            let crop_area = crop_area.clone();
            let request_preview_frame = request_preview_frame.clone();

            glib::timeout_add_local(Duration::from_millis(16), move || {
                if !state.borrow().is_playing_preview {
                    return glib::ControlFlow::Break;
                }
                let mut latest_frame: Option<(Vec<u8>, i32, i32, f64)> = None;
                let mut done = false;
                loop {
                    match rx.try_recv() {
                        Ok(PreviewMsg::Frame(buf, w, h, ts)) => {
                            latest_frame = Some((buf, w, h, ts));
                        }
                        Ok(PreviewMsg::Done) => {
                            done = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            done = true;
                            break;
                        }
                    }
                }

                if let Some((buf, w, h, ts)) = latest_frame {
                    let stride = w * 4;
                    if let Ok(surface) = cairo::ImageSurface::create_for_data(
                        buf,
                        cairo::Format::ARgb32,
                        w,
                        h,
                        stride,
                    ) {
                        let mut st = state.borrow_mut();
                        st.crop.surface = Some(surface);
                        st.crop.frame_size = (w, h);
                        st.suppress_trim_sync = true;
                        st.preview_time = ts;
                    }
                    scrub_adj.set_value(ts);
                    state.borrow_mut().suppress_trim_sync = false;
                    crop_area.queue_draw();
                }

                if done {
                    let restore_ts = state.borrow().preview_time;
                    stop_preview_playback(&state, &play_trim_btn);
                    request_preview_frame(restore_ts);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }

    // Crop mode toggle button
    {
        let state = state.clone();
        let crop_area = crop_area.clone();
        let crop_bar = crop_bar.clone();
        let refresh_crop_label = refresh_crop_label.clone();
        crop_toggle_btn.connect_toggled(move |btn| {
            let active = btn.is_active();
            state.borrow_mut().crop.enabled = active;
            crop_bar.set_visible(active);
            crop_area.queue_draw();
            refresh_crop_label();
        });
    }

    // Reset Crop button
    {
        let state = state.clone();
        let crop_area = crop_area.clone();
        let refresh_crop_label = refresh_crop_label.clone();
        reset_crop_btn.connect_clicked(move |_| {
            state.borrow_mut().crop.norm = (0.0, 0.0, 1.0, 1.0);
            crop_area.queue_draw();
            refresh_crop_label();
        });
    }

    // Quick trim buttons
    {
        let state = state.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        set_start_btn.connect_clicked(move |_| {
            let ts = state.borrow().preview_time;
            let max_start = (end_row.value() - 0.5).max(0.0);
            start_row.set_value(ts.min(max_start));
        });
    }
    {
        let state = state.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        set_end_btn.connect_clicked(move |_| {
            let ts = state.borrow().preview_time;
            let min_end = start_row.value() + 0.5;
            end_row.set_value(ts.max(min_end));
        });
    }
    {
        let state = state.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        reset_trim_btn.connect_clicked(move |_| {
            let dur = state
                .borrow()
                .media_info
                .as_ref()
                .map(|m| m.duration_secs)
                .unwrap_or(0.0);
            start_row.set_value(0.0);
            end_row.set_value(dur);
        });
    }

    // Drag & Drop support on the window
    let drop_target = gtk::DropTarget::new(gio::File::static_type(), gtk::gdk::DragAction::COPY);
    {
        let load_input_file = load_input_file.clone();
        drop_target.connect_drop(move |_target, value, _x, _y| {
            if let Ok(file) = value.get::<gio::File>() {
                if let Some(path) = file.path() {
                    load_input_file(path);
                    return true;
                }
            }
            false
        });
    }
    window.add_controller(drop_target);

    // File chooser helper shared by empty_choose_btn & open_btn
    let open_file_dialog = {
        let window = window.clone();
        let load_input_file = load_input_file.clone();
        move || {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some("Video Files"));
            filter.add_mime_type("video/*");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);

            let dialog = gtk::FileDialog::builder()
                .title("Select Video File")
                .filters(&filters)
                .build();

            let load_input_file = load_input_file.clone();
            dialog.open(Some(&window), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        load_input_file(path);
                    }
                }
            });
        }
    };

    {
        let open_file_dialog = open_file_dialog.clone();
        empty_choose_btn.connect_clicked(move |_| open_file_dialog());
    }
    {
        let open_file_dialog = open_file_dialog.clone();
        open_btn.connect_clicked(move |_| open_file_dialog());
    }

    // Window actions for Hamburger Menu
    {
        let action_open = gio::SimpleAction::new("open", None);
        let open_file_dialog = open_file_dialog.clone();
        action_open.connect_activate(move |_, _| open_file_dialog());
        window.add_action(&action_open);

        let action_about = gio::SimpleAction::new("about", None);
        let win_weak = window.downgrade();
        let logo_tex = logo_texture.clone();
        action_about.connect_activate(move |_, _| {
            if let Some(win) = win_weak.upgrade() {
                let mut builder = gtk::AboutDialog::builder()
                    .transient_for(&win)
                    .modal(true)
                    .program_name("Yotsuba")
                    .version("0.1.0")
                    .comments("GTK WebM & MP4 converter with two-pass FFmpeg encoding, live trimming, and interactive cropping.")
                    .copyright("Copyright © 2026 Elliot")
                    .license_type(gtk::License::Gpl30)
                    .authors(["Elliot"]);
                if let Some(ref tex) = logo_tex {
                    builder = builder.logo(tex);
                } else {
                    builder = builder.logo_icon_name(APP_ID);
                }
                let about = builder.build();
                about.add_credit_section("Powered by", &["FFmpeg", "GTK4", "Libadwaita", "MediaInfo"]);
                about.present();
            }
        });
        window.add_action(&action_about);

        let action_quit = gio::SimpleAction::new("quit", None);
        let app_weak = app.downgrade();
        action_quit.connect_activate(move |_, _| {
            if let Some(a) = app_weak.upgrade() {
                a.quit();
            }
        });
        window.add_action(&action_quit);
    }

    // MediaInfo dialog button
    {
        let state = state.clone();
        let window = window.clone();
        mediainfo_btn.connect_clicked(move |_| {
            let (path, info) = {
                let st = state.borrow();
                (st.input_path.clone(), st.media_info.clone())
            };
            let Some(path) = path else { return };
            let report = build_mediainfo_text(&path, info.as_ref());

            let tv = gtk::TextView::builder()
                .editable(false)
                .cursor_visible(false)
                .monospace(true)
                .wrap_mode(gtk::WrapMode::WordChar)
                .top_margin(12)
                .bottom_margin(12)
                .left_margin(14)
                .right_margin(14)
                .build();
            tv.buffer().set_text(&report);

            let scroll = gtk::ScrolledWindow::builder()
                .child(&tv)
                .min_content_width(520)
                .min_content_height(380)
                .vexpand(true)
                .build();

            let toolbar = adw::ToolbarView::new();
            toolbar.add_top_bar(&adw::HeaderBar::new());
            toolbar.set_content(Some(&scroll));

            let dlg = adw::Dialog::builder()
                .title("MediaInfo")
                .content_width(580)
                .content_height(460)
                .child(&toolbar)
                .build();
            dlg.present(Some(&window));
        });
    }

    // Copy error log button
    {
        let status_label = status_label.clone();
        let toast_overlay = toast_overlay.clone();
        copy_error_btn.connect_clicked(move |_| {
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&status_label.text());
                toast_overlay.add_toast(adw::Toast::new("Error log copied to clipboard"));
            }
        });
    }

    // View Encoded Output button
    {
        let state = state.clone();
        let window = window.clone();
        view_output_btn.connect_clicked(move |_| {
            if let Some(ref path) = state.borrow().last_output_path {
                let file = gio::File::for_path(path);
                let launcher = gtk::FileLauncher::new(Some(&file));
                launcher.launch(Some(&window), gio::Cancellable::NONE, |_| {});
            }
        });
    }

    // Save As button
    {
        let window = window.clone();
        let state = state.clone();
        let output_row = output_row.clone();
        save_as_btn.connect_clicked(move |_| {
            let suggested = state
                .borrow()
                .output_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("output.webm")
                .to_string();

            let dialog = gtk::FileDialog::builder()
                .title("Save Converted Video")
                .initial_name(&suggested)
                .build();

            let state = state.clone();
            let output_row = output_row.clone();
            dialog.save(Some(&window), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                            output_row.set_subtitle(&shorten_filename(name, 26));
                        }
                        state.borrow_mut().output_path = Some(path);
                    }
                }
            });
        });
    }

    // Live estimate & preview sync handlers
    {
        let refresh_estimates = refresh_estimates.clone();
        size_row.connect_value_notify(move |_| refresh_estimates());
    }
    {
        let refresh_estimates = refresh_estimates.clone();
        audio_row.connect_active_notify(move |_| refresh_estimates());
    }
    {
        let refresh_estimates = refresh_estimates.clone();
        codec_row.connect_selected_notify(move |_| refresh_estimates());
    }
    {
        let state = state.clone();
        let scrub_adj = scrub_adj.clone();
        let refresh_estimates = refresh_estimates.clone();
        start_row.connect_value_notify(move |row| {
            if !state.borrow().suppress_trim_sync {
                scrub_adj.set_value(row.value());
            }
            refresh_estimates();
        });
    }
    {
        let state = state.clone();
        let scrub_adj = scrub_adj.clone();
        let refresh_estimates = refresh_estimates.clone();
        end_row.connect_value_notify(move |row| {
            if !state.borrow().suppress_trim_sync {
                scrub_adj.set_value(row.value());
            }
            refresh_estimates();
        });
    }

    // Cancel button
    {
        let state = state.clone();
        let status_label = status_label.clone();
        cancel_btn.connect_clicked(move |_| {
            if let Some(ref flag) = state.borrow().cancel_flag {
                flag.store(true, Ordering::Relaxed);
                status_label.set_label("Cancelling...");
            }
        });
    }

    // Convert button
    {
        let state = state.clone();
        let codec_row = codec_row.clone();
        let size_row = size_row.clone();
        let audio_row = audio_row.clone();
        let subtitle_row = subtitle_row.clone();
        let two_pass_row = two_pass_row.clone();
        let extra_quality_row = extra_quality_row.clone();
        let res_row = res_row.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        let convert_btn = convert_btn.clone();
        let cancel_btn = cancel_btn.clone();
        let open_btn = open_btn.clone();
        let save_as_btn = save_as_btn.clone();
        let play_trim_btn = play_trim_btn.clone();
        let progress_bar = progress_bar.clone();
        let progress_box = progress_box.clone();
        let status_label = status_label.clone();
        let toast_overlay = toast_overlay.clone();
        let window = window.clone();

        let convert_btn_target = convert_btn.clone();
        convert_btn_target.connect_clicked(move |_| {
            stop_preview_playback(&state, &play_trim_btn);
            let (input_path, output_path, info, crop) = {
                let st = state.borrow();
                if st.is_encoding {
                    return;
                }
                let c = compute_crop_rect(&st);
                match (&st.input_path, &st.output_path, &st.media_info) {
                    (Some(i), Some(o), Some(m)) => (i.clone(), o.clone(), m.clone(), c),
                    _ => return,
                }
            };

            let codec = OutputCodec::all()
                .get(codec_row.selected() as usize)
                .copied()
                .unwrap_or(OutputCodec::WebmVp9);
            let max_resolution = MaxResolution::all()
                .get(res_row.selected() as usize)
                .copied()
                .unwrap_or(MaxResolution::Original);

            let start_val = start_row.value();
            let end_val = end_row.value();

            let opts = EncodeOptions {
                input_path,
                output_path,
                codec,
                target_size_mb: size_row.value(),
                include_audio: audio_row.is_active(),
                include_subtitles: subtitle_row.is_active(),
                two_pass: two_pass_row.is_active(),
                extra_quality: extra_quality_row.is_active(),
                max_resolution,
                start_secs: if start_val > 0.05 { Some(start_val) } else { None },
                end_secs: if end_val < info.duration_secs - 0.05 {
                    Some(end_val)
                } else {
                    None
                },
                crop,
            };

            let cancel_flag = Arc::new(AtomicBool::new(false));
            {
                let mut st = state.borrow_mut();
                st.is_encoding = true;
                st.cancel_flag = Some(cancel_flag.clone());
            }

            convert_btn.set_sensitive(false);
            open_btn.set_sensitive(false);
            save_as_btn.set_sensitive(false);
            cancel_btn.set_visible(true);
            progress_box.set_visible(true);
            progress_bar.set_fraction(0.0);
            status_label.set_label("Starting conversion...");

            let (tx, rx) = mpsc::channel::<EncodeProgress>();
            std::thread::spawn(move || {
                run_encode(&opts, &info, cancel_flag, |prog| {
                    let _ = tx.send(prog);
                });
            });

            let state = state.clone();
            let convert_btn = convert_btn.clone();
            let cancel_btn = cancel_btn.clone();
            let open_btn = open_btn.clone();
            let save_as_btn = save_as_btn.clone();
            let view_output_btn = view_output_btn.clone();
            let copy_error_btn = copy_error_btn.clone();
            let progress_bar = progress_bar.clone();
            let status_label = status_label.clone();
            let toast_overlay = toast_overlay.clone();
            let window = window.clone();

            view_output_btn.set_visible(false);
            copy_error_btn.set_visible(false);

            glib::timeout_add_local(Duration::from_millis(50), move || {
                let mut finished = false;
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        EncodeProgress::Stage { fraction, message } => {
                            progress_bar.set_fraction(fraction);
                            status_label.set_label(&message);
                        }
                        EncodeProgress::Finished {
                            output_path,
                            final_size_bytes,
                            target_size_bytes,
                        } => {
                            progress_bar.set_fraction(1.0);
                            let final_mb = final_size_bytes as f64 / (1024.0 * 1024.0);
                            let within = if final_size_bytes <= target_size_bytes {
                                "within limit"
                            } else {
                                "slightly over limit"
                            };
                            let fname = output_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("output");
                            status_label.set_label(&format!(
                                "Done: {fname} ({final_mb:.2} MB, {within})"
                            ));
                            state.borrow_mut().last_output_path = Some(output_path.clone());
                            view_output_btn.set_visible(true);

                            let toast = adw::Toast::builder()
                                .title(&format!("Saved {fname} ({final_mb:.2} MB)"))
                                .button_label("Open")
                                .build();
                            let open_path = output_path.clone();
                            let win_clone = window.clone();
                            toast.connect_button_clicked(move |_| {
                                let file = gio::File::for_path(&open_path);
                                let launcher = gtk::FileLauncher::new(Some(&file));
                                launcher.launch(Some(&win_clone), gio::Cancellable::NONE, |_| {});
                            });
                            toast_overlay.add_toast(toast);
                            finished = true;
                        }
                        EncodeProgress::Error(err) => {
                            status_label.set_label(&format!("Error: {err}"));
                            copy_error_btn.set_visible(true);
                            toast_overlay.add_toast(adw::Toast::new("Conversion failed"));
                            finished = true;
                        }
                        EncodeProgress::Cancelled => {
                            progress_bar.set_fraction(0.0);
                            status_label.set_label("Cancelled");
                            toast_overlay.add_toast(adw::Toast::new("Conversion cancelled"));
                            finished = true;
                        }
                    }
                }

                if finished {
                    let mut st = state.borrow_mut();
                    st.is_encoding = false;
                    st.cancel_flag = None;
                    convert_btn.set_sensitive(true);
                    open_btn.set_sensitive(true);
                    save_as_btn.set_sensitive(true);
                    cancel_btn.set_visible(false);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }

    window.present();
}

fn stop_preview_playback(state: &Rc<RefCell<AppState>>, play_trim_btn: &gtk::Button) {
    let mut st = state.borrow_mut();
    if st.is_playing_preview {
        if let Some(ref flag) = st.preview_stop_flag {
            flag.store(true, Ordering::Relaxed);
        }
        st.is_playing_preview = false;
        st.preview_stop_flag = None;
        drop(st);
        play_trim_btn.set_icon_name("media-playback-start-symbolic");
    }
}

fn start_frame_fetch(state: Rc<RefCell<AppState>>, crop_area: gtk::DrawingArea, ts: f64) {
    let path = {
        let mut st = state.borrow_mut();
        if st.frame_in_flight {
            st.pending_preview_ts = Some(ts);
            return;
        }
        let Some(p) = st.input_path.clone() else {
            return;
        };
        st.frame_in_flight = true;
        st.pending_preview_ts = None;
        p
    };

    let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
    std::thread::spawn(move || {
        let _ = tx.send(extract_frame_jpeg(&path, ts));
    });

    glib::timeout_add_local(Duration::from_millis(16), move || match rx.try_recv() {
        Ok(res) => {
            if let Ok(bytes) = res {
                if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)) {
                    let w = tex.width();
                    let h = tex.height();
                    let stride = (w as usize) * 4;
                    let mut buf = vec![0u8; stride * (h as usize)];
                    tex.download(&mut buf, stride);
                    if let Ok(surface) = cairo::ImageSurface::create_for_data(
                        buf,
                        cairo::Format::ARgb32,
                        w,
                        h,
                        stride as i32,
                    ) {
                        let mut st = state.borrow_mut();
                        if !st.is_playing_preview {
                            st.crop.surface = Some(surface);
                            st.crop.frame_size = (w, h);
                        }
                    }
                    crop_area.queue_draw();
                }
            }
            let next_ts = {
                let mut st = state.borrow_mut();
                st.frame_in_flight = false;
                st.pending_preview_ts.take()
            };
            if let Some(next) = next_ts {
                start_frame_fetch(state.clone(), crop_area.clone(), next);
            }
            glib::ControlFlow::Break
        }
        Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
        Err(mpsc::TryRecvError::Disconnected) => {
            state.borrow_mut().frame_in_flight = false;
            glib::ControlFlow::Break
        }
    });
}

fn fit_rect(dst_w: f64, dst_h: f64, src_w: f64, src_h: f64) -> (f64, f64, f64, f64) {
    let scale = (dst_w / src_w).min(dst_h / src_h);
    let rw = src_w * scale;
    let rh = src_h * scale;
    let rx = (dst_w - rw) * 0.5;
    let ry = (dst_h - rh) * 0.5;
    (rx, ry, rw, rh)
}

fn build_mediainfo_text(path: &Path, info: Option<&MediaInfo>) -> String {
    if let Ok(out) = std::process::Command::new("mediainfo").arg(path).output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !text.is_empty() {
                return text;
            }
        }
    }
    if let Some(m) = info {
        let size_mb = m.file_size_bytes as f64 / (1024.0 * 1024.0);
        format!(
            "General\nComplete name : {}\nFile size     : {:.2} MiB\nDuration      : {:.2} s\n\nVideo\nFormat        : {}\nWidth         : {} pixels\nHeight        : {} pixels\nFrame rate    : {:.3} FPS\n\nAudio\nPresent       : {}\n\nText\nSubtitles     : {}\n",
            path.display(),
            size_mb,
            m.duration_secs,
            m.video_codec,
            m.width,
            m.height,
            m.fps,
            if m.has_audio { "Yes" } else { "No" },
            if m.has_subtitles { "Yes" } else { "No" },
        )
    } else {
        format!("No media info available for {}", path.display())
    }
}

fn shorten_filename(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_string();
    }
    let keep_head = max_chars.saturating_sub(11).max(6);
    let keep_tail = 10.min(chars.len().saturating_sub(keep_head));
    let head: String = chars[..keep_head].iter().collect();
    let tail: String = chars[chars.len() - keep_tail..].iter().collect();
    format!("{head}…{tail}")
}

fn make_default_output_path(input: &Path, ext: &str) -> PathBuf {
    let parent = input.parent().unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    parent.join(format!("{stem}_4chan.{ext}"))
}
