use adw::prelude::*;
use libadwaita as adw;

use crate::encoder::MediaInfo;
use crate::{
    format_duration_words, friendly_audio_codec, friendly_channels, friendly_video_codec,
};

pub fn show_mediainfo_dialog(window: &adw::ApplicationWindow, m: &MediaInfo) {
    let group = adw::PreferencesGroup::new();
    let add_prop = |title: &str, value: &str| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(value)
            .subtitle_selectable(true)
            .css_classes(["property"])
            .build();
        group.add(&row);
    };

    add_prop("Duration", &format_duration_words(m.duration_secs));
    add_prop("Container", &m.container_format);
    add_prop(
        "File Size",
        &format!("{:.2} MiB", m.file_size_bytes as f64 / (1024.0 * 1024.0)),
    );
    add_prop("Dimensions", &format!("{} \u{00D7} {}", m.width, m.height));
    add_prop("Video Codec", &friendly_video_codec(&m.video_codec));
    add_prop("Dynamic Range", m.dynamic_range.label());
    add_prop("Frame Rate", &format!("{:.2} frames per second", m.fps));

    if m.has_audio {
        if let Some(ref ac) = m.audio_codec {
            add_prop("Audio Codec", &friendly_audio_codec(ac));
        }
        if let Some(sr) = m.audio_sample_rate {
            add_prop("Sample Rate", &format!("{:.2} kHz", sr as f64 / 1000.0));
        }
        if let Some(ch) = m.audio_channels {
            add_prop(
                "Channels",
                &friendly_channels(ch, m.audio_channel_layout.as_deref()),
            );
        }
    }

    let prefs = adw::PreferencesPage::new();
    prefs.add(&group);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&prefs));

    let dlg = adw::Dialog::builder()
        .title("Audio and Video Properties")
        .content_width(440)
        .content_height(560)
        .child(&toolbar)
        .build();
    dlg.present(Some(window));
}
