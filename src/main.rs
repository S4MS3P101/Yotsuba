mod assets;
mod encoder;
mod mpv_ffi;
mod mpv_player;
mod ui;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::gdk;
use libadwaita as adw;

use assets::{APP_ID, YOTSUBA_ICON_BYTES, install_custom_icons, load_css};
use encoder::{
    CropRect, EncodeOptions, EncodeProgress, MaxResolution, MediaInfo, OutputCodec,
    calculate_bitrates, probe_media, run_encode,
};
use mpv_player::MpvGlPlayer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragMode {
    None,
    Move,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    NewRect,
}

pub(crate) struct CropState {
    pub(crate) enabled: bool,
    pub(crate) norm: (f64, f64, f64, f64),
}

impl Default for CropState {
    fn default() -> Self {
        Self {
            enabled: false,
            norm: (0.0, 0.0, 1.0, 1.0),
        }
    }
}

pub(crate) struct AppState {
    pub(crate) input_path: Option<PathBuf>,
    pub(crate) output_path: Option<PathBuf>,
    pub(crate) last_output_path: Option<PathBuf>,
    pub(crate) media_info: Option<MediaInfo>,
    pub(crate) is_encoding: bool,
    pub(crate) cancel_flag: Option<Arc<AtomicBool>>,
    pub(crate) crop: CropState,
    pub(crate) preview_time: f64,
    pub(crate) suppress_trim_sync: bool,
    pub(crate) is_playing_preview: bool,
    pub(crate) frame_step_pending: bool,
    pub(crate) mpv_gl: Option<MpvGlPlayer>,
    pub(crate) encode_log: String,
    pub(crate) log_buffer: Option<gtk::TextBuffer>,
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
            is_playing_preview: false,
            frame_step_pending: false,
            mpv_gl: None,
            encode_log: String::new(),
            log_buffer: None,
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

fn launch_file(window: &adw::ApplicationWindow, path: &Path) {
    let file = gio::File::for_path(path);
    let launcher = gtk::FileLauncher::new(Some(&file));
    launcher.launch(Some(window), gio::Cancellable::NONE, |_| {});
}

fn connect_jump_to_trim(
    btn: &gtk::Button,
    state: &Rc<RefCell<AppState>>,
    play_trim_btn: &gtk::Button,
    scrub_adj: &gtk::Adjustment,
    trim_row: &adw::SpinRow,
) {
    let state = state.clone();
    let play_trim_btn = play_trim_btn.clone();
    let scrub_adj = scrub_adj.clone();
    let trim_row = trim_row.clone();
    btn.connect_clicked(move |_| {
        stop_preview_playback(&state, &play_trim_btn);
        scrub_adj.set_value(trim_row.value());
    });
}

fn connect_frame_step(
    btn: &gtk::Button,
    forward: bool,
    state: &Rc<RefCell<AppState>>,
    play_trim_btn: &gtk::Button,
    step_by: Rc<dyn Fn(f64)>,
) {
    let state = state.clone();
    let play_trim_btn = play_trim_btn.clone();
    btn.connect_clicked(move |_| {
        stop_preview_playback(&state, &play_trim_btn);
        let used_mpv = {
            let mut st = state.borrow_mut();
            if st.mpv_gl.as_ref().is_some_and(|m| m.is_ready()) {
                st.frame_step_pending = true;
                if let Some(ref mpv) = st.mpv_gl {
                    mpv.frame_step(forward);
                }
                true
            } else {
                false
            }
        };
        if !used_mpv {
            let fps = state
                .borrow()
                .media_info
                .as_ref()
                .map(|m| m.fps)
                .unwrap_or(30.0);
            let dir = if forward { 1.0 } else { -1.0 };
            step_by(dir / fps);
        }
    });
}

struct SidebarWidgets {
    size_row: adw::SpinRow,
    codec_row: gtk::DropDown,
    res_row: gtk::DropDown,
    output_row: adw::ActionRow,
    save_as_btn: gtk::Button,
    audio_row: adw::SwitchRow,
    subtitle_row: adw::SwitchRow,
    two_pass_row: adw::SwitchRow,
    extra_quality_row: adw::SwitchRow,
    brightness_row: adw::SpinRow,
    reset_brightness_btn: gtk::Button,
    start_row: adw::SpinRow,
    end_row: adw::SpinRow,
    jump_start_btn: gtk::Button,
    jump_end_btn: gtk::Button,
    bitrate_row: adw::ActionRow,
}

struct PlayerWidgets {
    crop_bar: gtk::Box,
    crop_label: gtk::Label,
    reset_crop_btn: gtk::Button,
    play_trim_btn: gtk::Button,
    jump_start_btn: gtk::Button,
    seek_back_1s_btn: gtk::Button,
    step_back_1f_btn: gtk::Button,
    step_fwd_1f_btn: gtk::Button,
    seek_fwd_1s_btn: gtk::Button,
    jump_end_btn: gtk::Button,
    set_start_btn: gtk::Button,
    set_end_btn: gtk::Button,
    reset_trim_btn: gtk::Button,
    crop_btn: gtk::Button,
    mediainfo_btn: gtk::Button,
    scrub_adj: gtk::Adjustment,
    timeline_overlay: gtk::DrawingArea,
    time_label: gtk::Label,
}

struct ActionWidgets {
    progress_box: gtk::Box,
    status_label: gtk::Label,
    copy_error_btn: gtk::Button,
    progress_bar: gtk::ProgressBar,
    preview_pill_btn: gtk::Button,
    log_btn: gtk::Button,
    view_output_btn: gtk::Button,
    convert_btn: gtk::Button,
    cancel_btn: gtk::Button,
}

fn build_ui(app: &adw::Application) {
    load_css();
    install_custom_icons();
    let mpv_gl = MpvGlPlayer::new();
    let state = Rc::new(RefCell::new(AppState {
        mpv_gl: Some(mpv_gl.clone()),
        ..AppState::default()
    }));

    let toast_overlay = adw::ToastOverlay::new();
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Yotsuba")
        .default_width(1020)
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
    app_section.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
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
            .description("WebM Converter For Bakas!")
            .child(&empty_choose_btn)
            .build()
    } else {
        adw::StatusPage::builder()
            .icon_name(APP_ID)
            .title("Yotsuba")
            .description("WebM Converter For Bakas!")
            .child(&empty_choose_btn)
            .build()
    };
    empty_toolbar.set_content(Some(&status_page));
    root_stack.add_named(&empty_toolbar, Some("empty"));

    // =========================================================
    // 2. WORKSPACE (Constrict-inspired AdwOverlaySplitView)
    // =========================================================
    let split_view = adw::OverlaySplitView::builder()
        .min_sidebar_width(340.0)
        .max_sidebar_width(380.0)
        .sidebar_width_fraction(0.36)
        .show_sidebar(true)
        .build();

    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        880.0,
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
    let target_group = adw::PreferencesGroup::builder().title("Output").build();

    let size_adj = gtk::Adjustment::new(4.0, 0.5, 100.0, 0.5, 1.0, 0.0);
    let size_row = adw::SpinRow::builder()
        .title("File Size Limit (MB)")
        .title_lines(1)
        .adjustment(&size_adj)
        .digits(1)
        .build();
    target_group.add(&size_row);

    let codec_strings: Vec<&str> = OutputCodec::all().iter().map(|c| c.label()).collect();
    let codec_model = gtk::StringList::new(&codec_strings);
    let codec_action_row = adw::ActionRow::builder()
        .title("Video Format")
        .title_lines(1)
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
    let res_action_row = adw::ActionRow::builder().title("Resolution").build();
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
        .active(false)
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
    let quality_group = adw::PreferencesGroup::builder().title("Quality").build();

    let two_pass_row = adw::SwitchRow::builder()
        .title("Two-Pass Encoding")
        .active(true)
        .build();
    quality_group.add(&two_pass_row);

    let extra_quality_row = adw::SwitchRow::builder()
        .title("High Quality Mode")
        .active(true)
        .build();
    quality_group.add(&extra_quality_row);

    let brightness_adj = gtk::Adjustment::new(0.0, -1.0, 1.0, 0.05, 0.25, 0.0);
    let brightness_row = adw::SpinRow::builder()
        .title("Brightness")
        .adjustment(&brightness_adj)
        .digits(2)
        .build();
    let reset_brightness_btn = gtk::Button::builder()
        .icon_name("fluent-undo-symbolic")
        .tooltip_text("Reset brightness")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    brightness_row.add_suffix(&reset_brightness_btn);
    quality_group.add(&brightness_row);

    prefs_page.add(&quality_group);

    // Group: Summary
    let trim_group = adw::PreferencesGroup::builder().title("Summary").build();

    let start_adj = gtk::Adjustment::new(0.0, 0.0, 36000.0, 0.1, 1.0, 0.0);
    let start_row = adw::SpinRow::builder()
        .title("Start (s)")
        .adjustment(&start_adj)
        .digits(1)
        .build();
    let jump_start_sidebar_btn = gtk::Button::builder()
        .icon_name("fluent-previous-symbolic")
        .tooltip_text("Jump to Trim Start")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    start_row.add_suffix(&jump_start_sidebar_btn);
    trim_group.add(&start_row);

    let end_adj = gtk::Adjustment::new(0.0, 0.1, 36000.0, 0.1, 1.0, 0.0);
    let end_row = adw::SpinRow::builder()
        .title("End (s)")
        .adjustment(&end_adj)
        .digits(1)
        .build();
    let jump_end_sidebar_btn = gtk::Button::builder()
        .icon_name("fluent-next-symbolic")
        .tooltip_text("Jump to Trim End")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    end_row.add_suffix(&jump_end_sidebar_btn);
    trim_group.add(&end_row);

    let bitrate_row = adw::ActionRow::builder()
        .title("Estimated Bitrate")
        .subtitle("Choose a video to calculate")
        .build();
    trim_group.add(&bitrate_row);

    prefs_page.add(&trim_group);

    let sidebar = SidebarWidgets {
        size_row,
        codec_row,
        res_row,
        output_row,
        save_as_btn,
        audio_row,
        subtitle_row,
        two_pass_row,
        extra_quality_row,
        brightness_row,
        reset_brightness_btn,
        start_row,
        end_row,
        jump_start_btn: jump_start_sidebar_btn,
        jump_end_btn: jump_end_sidebar_btn,
        bitrate_row,
    };
    let size_row = sidebar.size_row.clone();
    let codec_row = sidebar.codec_row.clone();
    let res_row = sidebar.res_row.clone();
    let output_row = sidebar.output_row.clone();
    let save_as_btn = sidebar.save_as_btn.clone();
    let audio_row = sidebar.audio_row.clone();
    let subtitle_row = sidebar.subtitle_row.clone();
    let two_pass_row = sidebar.two_pass_row.clone();
    let extra_quality_row = sidebar.extra_quality_row.clone();
    let brightness_row = sidebar.brightness_row.clone();
    let reset_brightness_btn = sidebar.reset_brightness_btn.clone();
    let start_row = sidebar.start_row.clone();
    let end_row = sidebar.end_row.clone();
    let jump_start_sidebar_btn = sidebar.jump_start_btn.clone();
    let jump_end_sidebar_btn = sidebar.jump_end_btn.clone();
    let bitrate_row = sidebar.bitrate_row.clone();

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
        .margin_start(12)
        .margin_end(12)
        .build();

    main_box.append(mpv_gl.widget());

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
        .icon_name("fluent-replay-symbolic")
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

    let controls_row = gtk::CenterBox::builder().css_classes(["media-bar"]).build();

    let center_controls = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(2)
        .valign(gtk::Align::Center)
        .build();

    let play_trim_btn = gtk::Button::builder()
        .icon_name("fluent-play-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("Play or pause preview")
        .build();

    let jump_start_btn = gtk::Button::builder()
        .icon_name("fluent-previous-symbolic")
        .tooltip_text("Jump to Trim Start")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let seek_back_1s_btn = gtk::Button::builder()
        .icon_name("fluent-rewind-symbolic")
        .tooltip_text("Back 1 second")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let step_back_1f_btn = gtk::Button::builder()
        .icon_name("fluent-chevron-left-symbolic")
        .tooltip_text("Back 1 frame")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let step_fwd_1f_btn = gtk::Button::builder()
        .icon_name("fluent-chevron-right-symbolic")
        .tooltip_text("Forward 1 frame")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let seek_fwd_1s_btn = gtk::Button::builder()
        .icon_name("fluent-fast-forward-symbolic")
        .tooltip_text("Forward 1 second")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let jump_end_btn = gtk::Button::builder()
        .icon_name("fluent-next-symbolic")
        .tooltip_text("Jump to Trim End")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();

    let set_start_btn = gtk::Button::builder()
        .icon_name("fluent-set-start-symbolic")
        .tooltip_text("Set Trim Start Here")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let set_end_btn = gtk::Button::builder()
        .icon_name("fluent-set-end-symbolic")
        .tooltip_text("Set Trim End Here")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    let reset_trim_btn = gtk::Button::builder()
        .icon_name("fluent-undo-symbolic")
        .tooltip_text("Reset Trim")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();

    let end_controls = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();

    let crop_btn = gtk::Button::builder()
        .icon_name("crop-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("Crop video…")
        .build();

    let mediainfo_btn = gtk::Button::builder()
        .icon_name("mediainfo-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("Audio and Video Properties")
        .build();

    end_controls.append(&crop_btn);
    end_controls.append(&mediainfo_btn);

    center_controls.append(&set_start_btn);
    center_controls.append(&jump_start_btn);
    center_controls.append(&seek_back_1s_btn);
    center_controls.append(&step_back_1f_btn);
    center_controls.append(&play_trim_btn);
    center_controls.append(&step_fwd_1f_btn);
    center_controls.append(&seek_fwd_1s_btn);
    center_controls.append(&jump_end_btn);
    center_controls.append(&set_end_btn);
    center_controls.append(&reset_trim_btn);

    controls_row.set_center_widget(Some(&center_controls));
    controls_row.set_end_widget(Some(&end_controls));

    // Timeline scrubber
    let scrub_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .build();
    let scrub_adj = gtk::Adjustment::new(0.0, 0.0, 1.0, 0.1, 1.0, 0.0);
    let timeline_scrubber =
        ui::timeline_scrubber::build_timeline_scrubber(&state, &scrub_adj, &start_adj, &end_adj);
    let timeline_overlay = timeline_scrubber.widget.clone();

    let time_label = gtk::Label::builder()
        .label("0:00.00 / 0:00")
        .css_classes(["caption", "numeric", "dim-label"])
        .halign(gtk::Align::End)
        .build();
    scrub_box.append(&timeline_overlay);
    scrub_box.append(&time_label);

    let player = PlayerWidgets {
        crop_bar,
        crop_label,
        reset_crop_btn,
        play_trim_btn,
        jump_start_btn,
        seek_back_1s_btn,
        step_back_1f_btn,
        step_fwd_1f_btn,
        seek_fwd_1s_btn,
        jump_end_btn,
        set_start_btn,
        set_end_btn,
        reset_trim_btn,
        crop_btn,
        mediainfo_btn,
        scrub_adj,
        timeline_overlay,
        time_label,
    };
    let crop_bar = player.crop_bar.clone();
    let crop_label = player.crop_label.clone();
    let reset_crop_btn = player.reset_crop_btn.clone();
    let play_trim_btn = player.play_trim_btn.clone();
    let jump_start_btn = player.jump_start_btn.clone();
    let seek_back_1s_btn = player.seek_back_1s_btn.clone();
    let step_back_1f_btn = player.step_back_1f_btn.clone();
    let step_fwd_1f_btn = player.step_fwd_1f_btn.clone();
    let seek_fwd_1s_btn = player.seek_fwd_1s_btn.clone();
    let jump_end_btn = player.jump_end_btn.clone();
    let set_start_btn = player.set_start_btn.clone();
    let set_end_btn = player.set_end_btn.clone();
    let reset_trim_btn = player.reset_trim_btn.clone();
    let crop_btn = player.crop_btn.clone();
    let mediainfo_btn = player.mediainfo_btn.clone();
    let scrub_adj = player.scrub_adj.clone();
    let timeline_overlay = player.timeline_overlay.clone();
    let time_label = player.time_label.clone();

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
        .xalign(0.0)
        .hexpand(true)
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["dim-label", "caption"])
        .build();
    let status_scroll = gtk::ScrolledWindow::builder()
        .child(&status_label)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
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
        .icon_name("fluent-play-symbolic")
        .label("Preview")
        .build();
    let preview_pill_btn = gtk::Button::builder()
        .child(&preview_pill_content)
        .css_classes(["pill"])
        .valign(gtk::Align::Center)
        .tooltip_text("Preview trimmed & cropped output")
        .build();

    let log_btn = gtk::Button::builder()
        .icon_name("utilities-terminal-symbolic")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .tooltip_text("View encoding log")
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
    action_row.append(&log_btn);
    action_row.append(&action_spacer);
    action_row.append(&end_action_box);
    bottom_bar.append(&action_row);

    content_toolbar.add_bottom_bar(&bottom_bar);
    split_view.set_content(Some(&content_toolbar));
    root_stack.add_named(&split_view, Some("workspace"));
    root_stack.set_visible_child_name("empty");

    let actions = ActionWidgets {
        progress_box,
        status_label,
        copy_error_btn,
        progress_bar,
        preview_pill_btn,
        log_btn,
        view_output_btn,
        convert_btn,
        cancel_btn,
    };
    let progress_box = actions.progress_box.clone();
    let status_label = actions.status_label.clone();
    let copy_error_btn = actions.copy_error_btn.clone();
    let progress_bar = actions.progress_bar.clone();
    let preview_pill_btn = actions.preview_pill_btn.clone();
    let log_btn = actions.log_btn.clone();
    let view_output_btn = actions.view_output_btn.clone();
    let convert_btn = actions.convert_btn.clone();
    let cancel_btn = actions.cancel_btn.clone();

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

    // Helper: seek preview frame at `ts` via libmpv OpenGL
    let request_preview_frame = {
        let state = state.clone();
        move |ts: f64| {
            let st = state.borrow();
            if let Some(ref mpv) = st.mpv_gl {
                mpv.seek(ts, true);
            }
        }
    };

    // Sync libmpv playback / frame-step position with scrubber
    {
        let state = state.clone();
        let mpv_gl = mpv_gl.clone();
        let mpv_widget = mpv_gl.widget().clone();
        let scrub_adj = scrub_adj.clone();
        let play_trim_btn = play_trim_btn.clone();
        mpv_widget.add_tick_callback(move |_, _| {
            let (playing, step_pending, prev_ts) = {
                let st = state.borrow();
                (
                    st.is_playing_preview,
                    st.frame_step_pending,
                    st.preview_time,
                )
            };
            let res = mpv_gl.poll_events(step_pending);

            if playing {
                if let Some(ts) = res.time_pos
                    && (ts - prev_ts).abs() >= 0.08
                {
                    {
                        let mut st = state.borrow_mut();
                        st.suppress_trim_sync = true;
                        st.preview_time = ts;
                    }
                    scrub_adj.set_value(ts);
                    state.borrow_mut().suppress_trim_sync = false;
                }
                if res.playback_ended {
                    let restore_ts = state.borrow().preview_time;
                    stop_preview_playback(&state, &play_trim_btn);
                    mpv_gl.seek(restore_ts, true);
                }
            } else if step_pending
                && let Some(ts) = res.time_pos
                && (ts - prev_ts).abs() > 0.001
            {
                {
                    let mut st = state.borrow_mut();
                    st.frame_step_pending = false;
                    st.suppress_trim_sync = true;
                    st.preview_time = ts;
                }
                scrub_adj.set_value(ts);
                state.borrow_mut().suppress_trim_sync = false;
            }
            glib::ControlFlow::Continue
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
        let brightness_row = brightness_row.clone();
        let status_label = status_label.clone();
        let progress_bar = progress_bar.clone();
        let progress_box = progress_box.clone();
        let toast_overlay = toast_overlay.clone();
        let refresh_estimates = refresh_estimates.clone();
        let refresh_crop_label = refresh_crop_label.clone();
        let request_preview_frame = request_preview_frame.clone();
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
            let brightness_row = brightness_row.clone();
            let toast_overlay = toast_overlay.clone();
            let refresh_estimates = refresh_estimates.clone();
            let refresh_crop_label = refresh_crop_label.clone();
            let request_preview_frame = request_preview_frame.clone();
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

                    let preview_ts = 0.0_f64;
                    {
                        let mut st = state.borrow_mut();
                        st.suppress_trim_sync = true;
                        st.input_path = Some(path.clone());
                        st.output_path = Some(default_out);
                        st.crop = CropState::default();
                        st.preview_time = preview_ts;
                        st.media_info = Some(info.clone());
                        if let Some(ref mpv) = st.mpv_gl {
                            mpv.set_crop(None);
                            mpv.load(&path);
                        }
                    }

                    start_adj.set_upper(info.duration_secs);
                    start_adj.set_value(0.0);
                    end_adj.set_upper(info.duration_secs);
                    end_adj.set_value(info.duration_secs);
                    scrub_adj.set_upper(info.duration_secs);
                    scrub_adj.set_value(preview_ts);
                    time_label.set_label(&format!(
                        "{} / {}",
                        format_timestamp(preview_ts, true),
                        format_timestamp(info.duration_secs, false)
                    ));
                    state.borrow_mut().suppress_trim_sync = false;

                    root_stack.set_visible_child_name("workspace");
                    brightness_row.set_value(0.0);
                    crop_bar.set_visible(false);
                    convert_btn.set_sensitive(true);
                    refresh_crop_label();
                    refresh_estimates();
                    request_preview_frame(preview_ts);
                    glib::ControlFlow::Break
                }
                Ok(Err(err)) => {
                    toast_overlay
                        .add_toast(adw::Toast::new(&format!("Failed to read video: {err}")));
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            });
        }
    };

    // Scrubber change handler (exact seek coalesced by pending_seek)
    {
        let state = state.clone();
        let time_label = time_label.clone();
        let play_trim_btn = play_trim_btn.clone();
        let timeline_overlay = timeline_overlay.clone();
        let request_preview_frame = request_preview_frame.clone();
        let last_time_label = RefCell::new(String::new());
        scrub_adj.connect_value_changed(move |adj| {
            let ts = adj.value();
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
            let text = format!(
                "{} / {}",
                format_timestamp(ts, true),
                format_timestamp(dur, false)
            );
            if *last_time_label.borrow() != text {
                time_label.set_label(&text);
                *last_time_label.borrow_mut() = text;
            }
            timeline_overlay.queue_draw();
            if !suppress {
                stop_preview_playback(&state, &play_trim_btn);
                request_preview_frame(ts);
            }
        });
    }

    // Frame stepping & jump transport handlers
    let step_by: Rc<dyn Fn(f64)> = {
        let state = state.clone();
        let scrub_adj = scrub_adj.clone();
        let play_trim_btn = play_trim_btn.clone();
        Rc::new(move |delta_secs: f64| {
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
            {
                let mut st = state.borrow_mut();
                st.suppress_trim_sync = true;
                st.preview_time = target;
            }
            scrub_adj.set_value(target);
            {
                let mut st = state.borrow_mut();
                st.suppress_trim_sync = false;
                if let Some(ref mpv) = st.mpv_gl {
                    mpv.seek(target, true);
                }
            }
        })
    };

    {
        let step_by = step_by.clone();
        seek_back_1s_btn.connect_clicked(move |_| step_by(-1.0));
    }
    {
        let step_by = step_by.clone();
        seek_fwd_1s_btn.connect_clicked(move |_| step_by(1.0));
    }
    connect_frame_step(
        &step_back_1f_btn,
        false,
        &state,
        &play_trim_btn,
        step_by.clone(),
    );
    connect_frame_step(&step_fwd_1f_btn, true, &state, &play_trim_btn, step_by);
    connect_jump_to_trim(
        &jump_start_sidebar_btn,
        &state,
        &play_trim_btn,
        &scrub_adj,
        &start_row,
    );
    connect_jump_to_trim(
        &jump_end_sidebar_btn,
        &state,
        &play_trim_btn,
        &scrub_adj,
        &end_row,
    );
    connect_jump_to_trim(
        &jump_start_btn,
        &state,
        &play_trim_btn,
        &scrub_adj,
        &start_row,
    );
    connect_jump_to_trim(&jump_end_btn, &state, &play_trim_btn, &scrub_adj, &end_row);

    // Separate Output Preview window (shows final trim, crop, brightness, audio, subtitles)
    {
        let state = state.clone();
        let window = window.clone();
        let play_trim_btn = play_trim_btn.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        let audio_row = audio_row.clone();
        let subtitle_row = subtitle_row.clone();
        let brightness_row = brightness_row.clone();
        let res_row = res_row.clone();

        preview_pill_btn.connect_clicked(move |_| {
            if state.borrow().is_playing_preview {
                stop_preview_playback(&state, &play_trim_btn);
            }

            let (path, info, crop_tuple) = {
                let st = state.borrow();
                let Some(ref path) = st.input_path else {
                    return;
                };
                let Some(ref info) = st.media_info else {
                    return;
                };
                let c = compute_crop_rect(&st).map(|c| (c.width, c.height, c.x, c.y));
                (path.clone(), info.clone(), c)
            };

            let trim_start = start_row.value().max(0.0);
            let trim_end = end_row
                .value()
                .min(info.duration_secs)
                .max(trim_start + 0.1);
            let include_audio = audio_row.is_active();
            let include_subs = subtitle_row.is_active();
            let brightness = brightness_row.value();

            let max_res = MaxResolution::all()
                .get(res_row.selected() as usize)
                .copied()
                .unwrap_or(MaxResolution::Original);

            ui::preview_dialog::show_preview_dialog(
                &window,
                ui::preview_dialog::PreviewDialogConfig {
                    path,
                    info,
                    crop_tuple,
                    trim_start,
                    trim_end,
                    include_audio,
                    include_subs,
                    brightness,
                    max_res,
                },
            );
        });
    }

    // Play / Pause / Resume Trimmed & Cropped Preview (libmpv OpenGL)
    {
        let state = state.clone();
        let play_trim_btn = play_trim_btn.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        let audio_row = audio_row.clone();
        let subtitle_row = subtitle_row.clone();

        let play_btn_target = play_trim_btn.clone();
        play_btn_target.connect_clicked(move |_| {
            if state.borrow().is_playing_preview {
                stop_preview_playback(&state, &play_trim_btn);
                return;
            }

            let (info, cur_ts) = {
                let st = state.borrow();
                let Some(ref info) = st.media_info else {
                    return;
                };
                (info.clone(), st.preview_time)
            };

            let trim_start = start_row.value().max(0.0);
            let end_secs = end_row
                .value()
                .min(info.duration_secs)
                .max(trim_start + 0.1);
            // Resume from current playhead if inside [trim_start, end_secs - 0.15], else start at trim_start
            let play_from = if cur_ts >= trim_start && cur_ts < end_secs - 0.15 {
                cur_ts
            } else {
                trim_start
            };
            let include_subs = subtitle_row.is_active();
            let include_audio = audio_row.is_active();

            {
                let mut st = state.borrow_mut();
                st.is_playing_preview = true;
                if let Some(ref mpv) = st.mpv_gl {
                    mpv.play(play_from, end_secs, include_audio, include_subs);
                }
            }
            play_trim_btn.set_icon_name("fluent-pause-symbolic");
        });
    }

    // Separate Crop Editor window button
    {
        let state = state.clone();
        let window = window.clone();
        let crop_bar = crop_bar.clone();
        let play_trim_btn = play_trim_btn.clone();
        let refresh_crop_label = Rc::new(refresh_crop_label.clone());
        let refresh_estimates = Rc::new(refresh_estimates.clone());
        crop_btn.connect_clicked(move |_| {
            if state.borrow().is_playing_preview {
                stop_preview_playback(&state, &play_trim_btn);
            }

            let (path, src_w, src_h, cur_ts, initial_norm) = {
                let st = state.borrow();
                let Some(ref path) = st.input_path else {
                    return;
                };
                let Some(ref info) = st.media_info else {
                    return;
                };
                (
                    path.clone(),
                    info.width,
                    info.height,
                    st.preview_time,
                    st.crop.norm,
                )
            };

            ui::crop_dialog::show_crop_dialog(
                &window,
                &state,
                &crop_bar,
                ui::crop_dialog::CropDialogConfig {
                    path,
                    src_w,
                    src_h,
                    cur_ts,
                    initial_norm,
                    refresh_crop_label: refresh_crop_label.clone(),
                    refresh_estimates: refresh_estimates.clone(),
                },
            );
        });
    }

    // Reset Crop button on main window
    {
        let state = state.clone();
        let crop_bar = crop_bar.clone();
        let refresh_crop_label = refresh_crop_label.clone();
        let refresh_estimates = refresh_estimates.clone();
        reset_crop_btn.connect_clicked(move |_| {
            {
                let mut st = state.borrow_mut();
                st.crop.enabled = false;
                st.crop.norm = (0.0, 0.0, 1.0, 1.0);
                if let Some(ref mpv) = st.mpv_gl {
                    mpv.set_crop(None);
                }
            }
            crop_bar.set_visible(false);
            refresh_crop_label();
            refresh_estimates();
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
            if let Ok(file) = value.get::<gio::File>()
                && let Some(path) = file.path()
            {
                load_input_file(path);
                return true;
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
                if let Ok(file) = res
                    && let Some(path) = file.path()
                {
                    load_input_file(path);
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

        let action_shortcuts = gio::SimpleAction::new("shortcuts", None);
        let win_weak = window.downgrade();
        action_shortcuts.connect_activate(move |_, _| {
            if let Some(win) = win_weak.upgrade() {
                ui::shortcuts_dialog::show_shortcuts_dialog(&win);
            }
        });
        window.add_action(&action_shortcuts);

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
                    .comments("WebM Converter For Bakas!")
                    .copyright("Copyright © 2026 Elliot")
                    .license_type(gtk::License::Gpl30)
                    .authors(["Elliot"]);
                if let Some(ref tex) = logo_tex {
                    builder = builder.logo(tex);
                } else {
                    builder = builder.logo_icon_name(APP_ID);
                }
                let about = builder.build();
                about.add_credit_section(
                    "Powered by",
                    &["Rust", "FFmpeg", "libmpv", "GTK4", "Libadwaita"],
                );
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

    // Audio and Video Properties dialog button (Nautilus-style)
    {
        let state = state.clone();
        let window = window.clone();
        mediainfo_btn.connect_clicked(move |_| {
            let (path, info) = {
                let st = state.borrow();
                (st.input_path.clone(), st.media_info.clone())
            };
            let Some(_path) = path else { return };
            let Some(m) = info else { return };
            ui::mediainfo_dialog::show_mediainfo_dialog(&window, &m);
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
                launch_file(&window, path);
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
                if let Ok(file) = res
                    && let Some(path) = file.path()
                {
                    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                        output_row.set_subtitle(&shorten_filename(name, 26));
                    }
                    state.borrow_mut().output_path = Some(path);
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
        brightness_row.connect_value_notify(move |row| {
            let val = row.value();
            if let Some(ref mpv) = state.borrow().mpv_gl {
                mpv.set_brightness(val);
            }
        });
    }
    {
        let brightness_row = brightness_row.clone();
        reset_brightness_btn.connect_clicked(move |_| {
            brightness_row.set_value(0.0);
        });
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
        let brightness_row = brightness_row.clone();
        let res_row = res_row.clone();
        let start_row = start_row.clone();
        let end_row = end_row.clone();
        let convert_btn = convert_btn.clone();
        let cancel_btn = cancel_btn.clone();
        let open_btn = open_btn.clone();
        let save_as_btn = save_as_btn.clone();
        let view_output_btn = view_output_btn.clone();
        let copy_error_btn = copy_error_btn.clone();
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
                output_path: output_path.clone(),
                codec,
                target_size_mb: size_row.value(),
                include_audio: audio_row.is_active(),
                include_subtitles: subtitle_row.is_active(),
                two_pass: two_pass_row.is_active(),
                extra_quality: extra_quality_row.is_active(),
                max_resolution,
                start_secs: if start_val > 0.05 {
                    Some(start_val)
                } else {
                    None
                },
                end_secs: if end_val < info.duration_secs - 0.05 {
                    Some(end_val)
                } else {
                    None
                },
                crop,
                brightness: brightness_row.value(),
            };

            let begin_encode = {
                let state = state.clone();
                let convert_btn = convert_btn.clone();
                let cancel_btn = cancel_btn.clone();
                let open_btn = open_btn.clone();
                let save_as_btn = save_as_btn.clone();
                let view_output_btn = view_output_btn.clone();
                let copy_error_btn = copy_error_btn.clone();
                let progress_bar = progress_bar.clone();
                let progress_box = progress_box.clone();
                let status_label = status_label.clone();
                let toast_overlay = toast_overlay.clone();
                let window = window.clone();
                move |opts: EncodeOptions, info: MediaInfo| {
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    {
                        let mut st = state.borrow_mut();
                        st.is_encoding = true;
                        st.cancel_flag = Some(cancel_flag.clone());
                        st.encode_log.clear();
                        if let Some(ref buf) = st.log_buffer {
                            buf.set_text("");
                        }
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
                                EncodeProgress::Log(line) => {
                                    let mut st = state.borrow_mut();
                                    st.encode_log.push_str(&line);
                                    st.encode_log.push('\n');
                                    if let Some(ref buf) = st.log_buffer {
                                        let mut end = buf.end_iter();
                                        buf.insert(&mut end, &line);
                                        buf.insert(&mut end, "\n");
                                    }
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
                                        .title(format!("Saved {fname} ({final_mb:.2} MB)"))
                                        .button_label("Open")
                                        .build();
                                    let open_path = output_path.clone();
                                    let win_clone = window.clone();
                                    toast.connect_button_clicked(move |_| {
                                        launch_file(&win_clone, &open_path);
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
                                    toast_overlay
                                        .add_toast(adw::Toast::new("Conversion cancelled"));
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
                }
            };

            if output_path.exists() {
                let fname = output_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output");
                let dlg = adw::AlertDialog::builder()
                    .heading("Replace Existing File?")
                    .body(format!(
                        "A file named \"{fname}\" already exists. Do you want to replace it?"
                    ))
                    .close_response("cancel")
                    .default_response("cancel")
                    .build();
                dlg.add_responses(&[("cancel", "Cancel"), ("replace", "Replace")]);
                dlg.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
                dlg.choose(&window, gio::Cancellable::NONE, move |resp| {
                    if resp == "replace" {
                        begin_encode(opts, info);
                    }
                });
            } else {
                begin_encode(opts, info);
            }
        });
    }

    // View Encoding Log window (real-time and post-encode)
    {
        let state = state.clone();
        let window = window.clone();
        let toast_overlay = toast_overlay.clone();
        log_btn.connect_clicked(move |_| {
            ui::log_dialog::show_log_dialog(&window, &toast_overlay, &state);
        });
    }

    // Global keyboard shortcuts for workspace controls & timeline zoom reset
    {
        let key_ctrl = gtk::EventControllerKey::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let win_weak = window.downgrade();
        let root_stack = root_stack.clone();
        let play_trim_btn = play_trim_btn.clone();
        let jump_start_btn = jump_start_btn.clone();
        let jump_end_btn = jump_end_btn.clone();
        let seek_back_1s_btn = seek_back_1s_btn.clone();
        let seek_fwd_1s_btn = seek_fwd_1s_btn.clone();
        let step_back_1f_btn = step_back_1f_btn.clone();
        let step_fwd_1f_btn = step_fwd_1f_btn.clone();
        let set_start_btn = set_start_btn.clone();
        let set_end_btn = set_end_btn.clone();
        let reset_trim_btn = reset_trim_btn.clone();
        let crop_btn = crop_btn.clone();
        let mediainfo_btn = mediainfo_btn.clone();
        let preview_pill_btn = preview_pill_btn.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let Some(win) = win_weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);

            if ctrl && key == gdk::Key::question {
                ui::shortcuts_dialog::show_shortcuts_dialog(&win);
                return glib::Propagation::Stop;
            }
            if root_stack.visible_child_name().as_deref() != Some("workspace") {
                return glib::Propagation::Proceed;
            }
            if ctrl && (key == gdk::Key::_0 || key == gdk::Key::KP_0) {
                timeline_scrubber.reset_zoom();
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::plus || key == gdk::Key::KP_Add) {
                timeline_scrubber.zoom_by(1.25);
                return glib::Propagation::Stop;
            }
            if ctrl
                && (key == gdk::Key::minus
                    || key == gdk::Key::underscore
                    || key == gdk::Key::KP_Subtract)
            {
                timeline_scrubber.zoom_by(1.0 / 1.25);
                return glib::Propagation::Stop;
            }

            let is_editable = gtk::prelude::RootExt::focus(&win)
                .map(|w| w.is::<gtk::Editable>() || w.is::<gtk::Text>())
                .unwrap_or(false);
            if is_editable {
                return glib::Propagation::Proceed;
            }

            if ctrl {
                return glib::Propagation::Proceed;
            }

            match key {
                gdk::Key::space | gdk::Key::k | gdk::Key::K => play_trim_btn.emit_clicked(),
                gdk::Key::Left if shift => seek_back_1s_btn.emit_clicked(),
                gdk::Key::Right if shift => seek_fwd_1s_btn.emit_clicked(),
                gdk::Key::Left | gdk::Key::comma => step_back_1f_btn.emit_clicked(),
                gdk::Key::Right | gdk::Key::period => step_fwd_1f_btn.emit_clicked(),
                gdk::Key::j | gdk::Key::J => seek_back_1s_btn.emit_clicked(),
                gdk::Key::l | gdk::Key::L => seek_fwd_1s_btn.emit_clicked(),
                gdk::Key::i | gdk::Key::I => set_start_btn.emit_clicked(),
                gdk::Key::o | gdk::Key::O => set_end_btn.emit_clicked(),
                gdk::Key::Home | gdk::Key::bracketleft => jump_start_btn.emit_clicked(),
                gdk::Key::End | gdk::Key::bracketright => jump_end_btn.emit_clicked(),
                gdk::Key::r | gdk::Key::R => reset_trim_btn.emit_clicked(),
                gdk::Key::c | gdk::Key::C => crop_btn.emit_clicked(),
                gdk::Key::m | gdk::Key::M => mediainfo_btn.emit_clicked(),
                gdk::Key::p | gdk::Key::P => preview_pill_btn.emit_clicked(),
                gdk::Key::_0 | gdk::Key::KP_0 => timeline_scrubber.reset_zoom(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        window.add_controller(key_ctrl);
    }

    window.present();
}

fn stop_preview_playback(state: &Rc<RefCell<AppState>>, play_trim_btn: &gtk::Button) {
    let mut st = state.borrow_mut();
    if st.is_playing_preview {
        if let Some(ref mpv) = st.mpv_gl {
            mpv.pause();
        }
        st.is_playing_preview = false;
        drop(st);
        play_trim_btn.set_icon_name("fluent-play-symbolic");
    }
}

pub(crate) fn compute_crop_rect(st: &AppState) -> Option<CropRect> {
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
}

pub(crate) fn fit_rect(dst_w: f64, dst_h: f64, src_w: f64, src_h: f64) -> (f64, f64, f64, f64) {
    let scale = (dst_w / src_w).min(dst_h / src_h);
    let rw = src_w * scale;
    let rh = src_h * scale;
    let rx = (dst_w - rw) * 0.5;
    let ry = (dst_h - rh) * 0.5;
    (rx, ry, rw, rh)
}

pub(crate) fn format_timestamp(secs: f64, show_centis: bool) -> String {
    let clamped = secs.max(0.0);
    let total_centis = (clamped * 100.0).round() as u64;
    let total_secs = if show_centis {
        total_centis / 100
    } else {
        clamped.round() as u64
    };
    let centis = total_centis % 100;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let rem_secs = total_secs % 60;

    if hours > 0 {
        if show_centis {
            format!("{hours}:{mins:02}:{rem_secs:02}.{centis:02}")
        } else {
            format!("{hours}:{mins:02}:{rem_secs:02}")
        }
    } else if show_centis {
        format!("{mins}:{rem_secs:02}.{centis:02}")
    } else {
        format!("{mins}:{rem_secs:02}")
    }
}

pub(crate) fn format_duration_words(secs: f64) -> String {
    let total = secs.round() as u64;
    if total == 0 {
        return format!("{secs:.1} seconds");
    }
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_secs = total % 60;

    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(if hours == 1 {
            "1 hour".to_string()
        } else {
            format!("{hours} hours")
        });
    }
    if mins > 0 {
        parts.push(if mins == 1 {
            "1 minute".to_string()
        } else {
            format!("{mins} minutes")
        });
    }
    if rem_secs > 0 || parts.is_empty() {
        parts.push(if rem_secs == 1 {
            "1 second".to_string()
        } else {
            format!("{rem_secs} seconds")
        });
    }
    parts.join(" ")
}

pub(crate) fn friendly_video_codec(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "vp9" => "VP9".to_string(),
        "vp8" => "VP8".to_string(),
        "h264" | "avc" => "H.264".to_string(),
        "hevc" | "h265" => "H.265 (HEVC)".to_string(),
        "av1" => "AV1".to_string(),
        "mpeg4" => "MPEG-4".to_string(),
        "mpeg2video" => "MPEG-2".to_string(),
        "prores" => "Apple ProRes".to_string(),
        "theora" => "Theora".to_string(),
        other => other.to_uppercase(),
    }
}

pub(crate) fn friendly_audio_codec(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "opus" => "Opus".to_string(),
        "vorbis" => "Vorbis".to_string(),
        "aac" => "AAC".to_string(),
        "mp3" => "MP3".to_string(),
        "flac" => "FLAC".to_string(),
        "ac3" => "AC-3".to_string(),
        "eac3" => "E-AC-3".to_string(),
        other if other.starts_with("pcm_") => "PCM".to_string(),
        other => other.to_uppercase(),
    }
}

pub(crate) fn friendly_channels(channels: u32, layout: Option<&str>) -> String {
    match channels {
        1 => "Mono".to_string(),
        2 => "Stereo".to_string(),
        6 => "5.1 Surround".to_string(),
        8 => "7.1 Surround".to_string(),
        _ => match layout {
            Some(l) if !l.is_empty() => format!("{channels} channels ({l})"),
            _ => format!("{channels} channels"),
        },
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
    let candidate = parent.join(format!("{stem}.{ext}"));
    if candidate == input {
        parent.join(format!("{stem}_out.{ext}"))
    } else {
        candidate
    }
}
