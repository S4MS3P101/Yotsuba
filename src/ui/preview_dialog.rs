use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::glib;
use libadwaita as adw;

use crate::encoder::{MaxResolution, MediaInfo};
use crate::mpv_player::MpvGlPlayer;
use crate::format_timestamp;

pub struct PreviewDialogConfig {
    pub path: PathBuf,
    pub info: MediaInfo,
    pub crop_tuple: Option<(u32, u32, u32, u32)>,
    pub trim_start: f64,
    pub trim_end: f64,
    pub include_audio: bool,
    pub include_subs: bool,
    pub brightness: f64,
    pub max_res: MaxResolution,
}

pub fn show_preview_dialog(window: &adw::ApplicationWindow, cfg: PreviewDialogConfig) {
    let (base_w, base_h) = match cfg.crop_tuple {
        Some((cw, ch, _, _)) => (cw, ch),
        None => (cfg.info.width, cfg.info.height),
    };
    let (out_w, out_h) = match cfg.max_res.max_height() {
        Some(max_h) if base_h > max_h => {
            let w = ((base_w as f64 * (max_h as f64 / base_h as f64)).round() as u32 / 2) * 2;
            (w.max(2), max_h)
        }
        _ => ((base_w / 2) * 2, (base_h / 2) * 2),
    };

    let preview_win = adw::Window::builder()
        .transient_for(window)
        .modal(true)
        .title("Output Preview")
        .default_width(820)
        .default_height(560)
        .build();

    let header = adw::HeaderBar::new();

    let prev_mpv = MpvGlPlayer::new();
    prev_mpv.set_crop(cfg.crop_tuple);
    prev_mpv.set_brightness(cfg.brightness);
    prev_mpv.load(&cfg.path);
    prev_mpv.play(cfg.trim_start, cfg.trim_end, cfg.include_audio, cfg.include_subs);

    let prev_play_btn = gtk::Button::builder()
        .icon_name("fluent-pause-symbolic")
        .tooltip_text("Play or pause preview")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .build();
    let prev_replay_btn = gtk::Button::builder()
        .icon_name("fluent-replay-symbolic")
        .tooltip_text("Replay from trim start")
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .build();

    let prev_scrub_adj =
        gtk::Adjustment::new(cfg.trim_start, cfg.trim_start, cfg.trim_end, 0.05, 0.5, 0.0);
    let prev_scale = gtk::Scale::builder()
        .orientation(gtk::Orientation::Horizontal)
        .adjustment(&prev_scrub_adj)
        .draw_value(false)
        .hexpand(true)
        .build();

    let prev_time_label = gtk::Label::builder()
        .label(format!(
            "{} / {}",
            format_timestamp(0.0, true),
            format_timestamp(cfg.trim_end - cfg.trim_start, false)
        ))
        .css_classes(["caption", "numeric", "dim-label"])
        .build();

    let mut summary_parts = vec![format!("{out_w}×{out_h}")];
    summary_parts.push(if cfg.include_audio && cfg.info.has_audio {
        "Audio On".to_string()
    } else {
        "Muted".to_string()
    });
    if cfg.brightness.abs() > 0.005 {
        summary_parts.push(format!("Brightness {:+.2}", cfg.brightness));
    }
    if cfg.include_subs && cfg.info.has_subtitles {
        summary_parts.push("Subtitles".to_string());
    }
    let summary_label = gtk::Label::builder()
        .label(summary_parts.join(" • "))
        .css_classes(["caption", "dim-label"])
        .halign(gtk::Align::Start)
        .hexpand(true)
        .build();

    let suppress_scrub = Rc::new(std::cell::Cell::new(false));
    let cur_pos = Rc::new(std::cell::Cell::new(cfg.trim_start));

    let trim_start = cfg.trim_start;
    let trim_end = cfg.trim_end;
    let include_audio = cfg.include_audio;
    let include_subs = cfg.include_subs;

    {
        let prev_mpv = prev_mpv.clone();
        let prev_play_btn = prev_play_btn.clone();
        let cur_pos = cur_pos.clone();
        prev_play_btn.clone().connect_clicked(move |_| {
            if prev_mpv.is_playing() {
                prev_mpv.pause();
                prev_play_btn.set_icon_name("fluent-play-symbolic");
            } else {
                let start_at = {
                    let p = cur_pos.get();
                    if p >= trim_start && p < trim_end - 0.15 {
                        p
                    } else {
                        trim_start
                    }
                };
                prev_mpv.play(start_at, trim_end, include_audio, include_subs);
                prev_play_btn.set_icon_name("fluent-pause-symbolic");
            }
        });
    }

    {
        let prev_mpv = prev_mpv.clone();
        let prev_play_btn = prev_play_btn.clone();
        let suppress_scrub = suppress_scrub.clone();
        let prev_scrub_adj = prev_scrub_adj.clone();
        prev_replay_btn.connect_clicked(move |_| {
            suppress_scrub.set(true);
            prev_scrub_adj.set_value(trim_start);
            suppress_scrub.set(false);
            prev_mpv.play(trim_start, trim_end, include_audio, include_subs);
            prev_play_btn.set_icon_name("fluent-pause-symbolic");
        });
    }

    {
        let prev_mpv = prev_mpv.clone();
        let prev_play_btn = prev_play_btn.clone();
        let suppress_scrub = suppress_scrub.clone();
        let prev_time_label = prev_time_label.clone();
        let cur_pos = cur_pos.clone();
        let last_label = RefCell::new(String::new());
        prev_scale.connect_value_changed(move |scale| {
            let ts = scale.value();
            cur_pos.set(ts);
            let text = format!(
                "{} / {}",
                format_timestamp((ts - trim_start).max(0.0), true),
                format_timestamp(trim_end - trim_start, false)
            );
            if *last_label.borrow() != text {
                prev_time_label.set_label(&text);
                *last_label.borrow_mut() = text;
            }
            if !suppress_scrub.get() {
                prev_play_btn.set_icon_name("fluent-play-symbolic");
                prev_mpv.seek(ts, true);
            }
        });
    }

    {
        let prev_mpv = prev_mpv.clone();
        let prev_widget = prev_mpv.widget().clone();
        let prev_play_btn = prev_play_btn.clone();
        let prev_scrub_adj = prev_scrub_adj.clone();
        let suppress_scrub = suppress_scrub.clone();
        let cur_pos = cur_pos.clone();
        let last_scrub_ts = std::cell::Cell::new(trim_start);
        prev_widget.add_tick_callback(move |_, _| {
            let res = prev_mpv.poll_events(false);
            if prev_mpv.is_playing()
                && let Some(ts) = res.time_pos
            {
                let clamped = ts.clamp(trim_start, trim_end);
                cur_pos.set(clamped);
                if (clamped - last_scrub_ts.get()).abs() >= 0.03 {
                    last_scrub_ts.set(clamped);
                    suppress_scrub.set(true);
                    prev_scrub_adj.set_value(clamped);
                    suppress_scrub.set(false);
                }
            }
            if res.playback_ended {
                prev_play_btn.set_icon_name("fluent-play-symbolic");
            }
            glib::ControlFlow::Continue
        });
    }

    {
        let prev_mpv = prev_mpv.clone();
        preview_win.connect_close_request(move |_| {
            prev_mpv.pause();
            glib::Propagation::Proceed
        });
    }

    let controls_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .build();
    controls_box.append(&prev_play_btn);
    controls_box.append(&prev_replay_btn);
    controls_box.append(&prev_scale);
    controls_box.append(&prev_time_label);

    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["player-card"])
        .build();
    card.append(&controls_box);
    card.append(&summary_label);

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(14)
        .margin_end(14)
        .build();
    content.append(prev_mpv.widget());
    content.append(&card);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));

    preview_win.set_content(Some(&toolbar));
    preview_win.present();
}
