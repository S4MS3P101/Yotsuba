use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::{cairo, gdk, glib};
use gtk4::prelude::*;

use crate::AppState;

const RULER_PAD_X: f64 = 10.0;
const RULER_HEIGHT: f64 = 26.0;
const TOTAL_HEIGHT: i32 = 40;

#[derive(Clone, Copy)]
struct ScrubberViewState {
    zoom: f64,
    view_start: f64,
    last_dur: f64,
    hover_x: Option<f64>,
    is_hovered: bool,
    is_dragging: bool,
}

impl Default for ScrubberViewState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            view_start: 0.0,
            last_dur: 0.0,
            hover_x: None,
            is_hovered: false,
            is_dragging: false,
        }
    }
}

fn format_timecode(secs: f64, fps: f64) -> String {
    let clamped = secs.max(0.0);
    let safe_fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        30.0
    };
    let total_frames = (clamped * safe_fps).round() as u64;
    let fps_int = safe_fps.round().max(1.0) as u64;
    let ff = total_frames % fps_int;
    let total_secs = total_frames / fps_int;
    let ss = total_secs % 60;
    let mm = (total_secs / 60) % 60;
    let hh = total_secs / 3600;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

fn pick_major_interval(view_dur: f64, usable_w: f64, fps: f64) -> (f64, usize) {
    let safe_fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        30.0
    };
    let frame_dur = 1.0 / safe_fps;
    // Keep at least ~105px between timecode labels so HH:MM:SS:FF never overlaps
    let max_labels = (usable_w / 105.0).floor().max(2.0);
    let min_step = view_dur / max_labels;

    let candidates: [f64; 20] = [
        frame_dur,
        frame_dur * 2.0,
        frame_dur * 5.0,
        frame_dur * 10.0,
        frame_dur * 15.0,
        0.5,
        1.0,
        2.0,
        5.0,
        10.0,
        15.0,
        20.0,
        30.0,
        60.0,
        120.0,
        300.0,
        600.0,
        900.0,
        1800.0,
        3600.0,
    ];

    let mut chosen = (min_step / 600.0).ceil() * 600.0;
    for &step in &candidates {
        if step >= min_step && step < chosen {
            chosen = step;
        }
    }

    let subdivisions = if chosen <= frame_dur * 1.5 {
        1
    } else if chosen <= frame_dur * 2.5 {
        2
    } else {
        4
    };
    (chosen, subdivisions)
}

#[allow(deprecated)]
fn lookup_accent(area: &gtk::DrawingArea) -> (f64, f64, f64, f64) {
    if let Some(c) = area.style_context().lookup_color("accent_bg_color") {
        return (
            c.red() as f64,
            c.green() as f64,
            c.blue() as f64,
            c.alpha() as f64,
        );
    }
    (0.208, 0.518, 0.894, 1.0) // Adwaita Blue fallback (#3584e4)
}

pub struct TimelineScrubber {
    pub widget: gtk::DrawingArea,
    reset_zoom_fn: Rc<dyn Fn()>,
    zoom_by_fn: Rc<dyn Fn(f64)>,
}

impl TimelineScrubber {
    pub fn reset_zoom(&self) {
        (self.reset_zoom_fn)();
    }

    pub fn zoom_by(&self, factor: f64) {
        (self.zoom_by_fn)(factor);
    }
}

pub fn build_timeline_scrubber(
    state: &Rc<RefCell<AppState>>,
    scrub_adj: &gtk::Adjustment,
    start_adj: &gtk::Adjustment,
    end_adj: &gtk::Adjustment,
) -> TimelineScrubber {
    let area = gtk::DrawingArea::builder()
        .hexpand(true)
        .height_request(TOTAL_HEIGHT)
        .overflow(gtk::Overflow::Hidden)
        .build();
    area.add_css_class("timeline-scrubber");
    area.set_cursor_from_name(Some("pointer"));

    let view = Rc::new(RefCell::new(ScrubberViewState::default()));

    // Keep view window synced when video duration changes or playhead jumps outside view
    {
        let state = state.clone();
        let view = view.clone();
        let area = area.clone();
        scrub_adj.connect_changed(move |adj| {
            let new_dur = adj.upper().max(0.1);
            let mut v = view.borrow_mut();
            if (new_dur - v.last_dur).abs() > 0.05 {
                v.zoom = 1.0;
                v.view_start = 0.0;
                v.last_dur = new_dur;
            }
            drop(v);
            let _ = &state;
            area.queue_draw();
        });
    }
    {
        let state = state.clone();
        let view = view.clone();
        let area = area.clone();
        scrub_adj.connect_value_changed(move |adj| {
            let dur = state
                .borrow()
                .media_info
                .as_ref()
                .map(|m| m.duration_secs.max(0.1))
                .unwrap_or_else(|| adj.upper().max(0.1));
            let mut v = view.borrow_mut();
            let view_dur = (dur / v.zoom.max(1.0)).min(dur);
            let max_start = (dur - view_dur).max(0.0);
            let val = adj.value().clamp(0.0, dur);
            if val < v.view_start {
                v.view_start = (val - view_dur * 0.1).clamp(0.0, max_start);
            } else if val > v.view_start + view_dur {
                v.view_start = (val - view_dur * 0.9).clamp(0.0, max_start);
            }
            drop(v);
            area.queue_draw();
        });
    }

    {
        let state = state.clone();
        let view = view.clone();
        let start_adj = start_adj.clone();
        let end_adj = end_adj.clone();
        area.set_draw_func(move |widget, cr, width, height| {
            let w = width as f64;
            let h = height as f64;
            let usable = (w - RULER_PAD_X * 2.0).max(1.0);
            let ruler_y = RULER_HEIGHT.min(h - 8.0).max(16.0);

            let fg = widget.color();
            let (fr, fg_g, fb) = (fg.red() as f64, fg.green() as f64, fg.blue() as f64);
            let accent = lookup_accent(widget);

            // Slim recessed track strip beneath ruler baseline (theme-adaptive)
            cr.set_source_rgba(fr, fg_g, fb, 0.06);
            cr.rectangle(0.0, ruler_y, w, (h - ruler_y).max(0.0));
            let _ = cr.fill();

            // Ruler baseline
            cr.set_source_rgba(fr, fg_g, fb, 0.14);
            cr.set_line_width(1.0);
            cr.move_to(0.0, ruler_y + 0.5);
            cr.line_to(w, ruler_y + 0.5);
            let _ = cr.stroke();

            let st = state.borrow();
            let Some(ref info) = st.media_info else {
                return;
            };

            let dur = info.duration_secs.max(0.1);
            let fps = if info.fps.is_finite() && info.fps > 0.0 {
                info.fps
            } else {
                30.0
            };

            let v = *view.borrow();
            let zoom = v.zoom.max(1.0);
            let view_dur = (dur / zoom).min(dur).max(1.0 / fps);
            let view_start = v.view_start.clamp(0.0, (dur - view_dur).max(0.0));
            let view_end = view_start + view_dur;

            let to_x = |t: f64| RULER_PAD_X + ((t - view_start) / view_dur) * usable;

            let s_val = start_adj.value().clamp(0.0, dur);
            let e_val = end_adj.value().clamp(s_val, dur);
            let p_val = st.preview_time.clamp(0.0, dur);

            // Timecode labels + major & minor tick marks
            let (major_step, subdivisions) = pick_major_interval(view_dur, usable, fps);
            let minor_step = major_step / (subdivisions as f64);

            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
            cr.set_font_size(10.0);

            let first_idx = (view_start / major_step).floor().max(0.0) as usize;
            let last_idx = (view_end / major_step).ceil() as usize;

            for i in first_idx..=last_idx {
                let t = (i as f64) * major_step;
                if t > dur + 1e-6 {
                    break;
                }
                let x = to_x(t).round() + 0.5;
                if x >= RULER_PAD_X - 1.0 && x <= w - RULER_PAD_X + 1.0 {
                    // Major tick mark: alpha(@window_fg_color, 0.25)
                    cr.set_source_rgba(fr, fg_g, fb, 0.25);
                    cr.set_line_width(1.0);
                    cr.move_to(x, ruler_y - 10.0);
                    cr.line_to(x, ruler_y);
                    let _ = cr.stroke();

                    // Timecode label: alpha(@window_fg_color, 0.70)
                    let label = format_timecode(t, fps);
                    let ext = cr.text_extents(&label).ok();
                    let text_w = ext.map(|e| e.width()).unwrap_or(62.0);
                    let text_x = if i == 0 {
                        x
                    } else {
                        (x - text_w * 0.5).clamp(RULER_PAD_X, (w - text_w - 2.0).max(RULER_PAD_X))
                    };
                    if text_x + text_w <= w - 2.0 || i == 0 {
                        cr.set_source_rgba(fr, fg_g, fb, 0.70);
                        cr.move_to(text_x, ruler_y - 13.0);
                        let _ = cr.show_text(&label);
                    }
                }

                // Minor tick marks: alpha(@window_fg_color, 0.12)
                if subdivisions > 1 {
                    cr.set_source_rgba(fr, fg_g, fb, 0.12);
                    for sub in 1..subdivisions {
                        let sub_t = t + (sub as f64) * minor_step;
                        if sub_t > dur || sub_t > view_end {
                            break;
                        }
                        let sx = to_x(sub_t).round() + 0.5;
                        if sx >= RULER_PAD_X && sx <= w - RULER_PAD_X {
                            cr.move_to(sx, ruler_y - 4.0);
                            cr.line_to(sx, ruler_y);
                            let _ = cr.stroke();
                        }
                    }
                }
            }

            // Individual frame ticks when zoomed in far enough (>= 6px per frame)
            let px_per_frame = (usable / view_dur) / fps;
            if px_per_frame >= 6.0 && major_step > (1.5 / fps) {
                cr.set_source_rgba(fr, fg_g, fb, 0.12);
                cr.set_line_width(1.0);
                let first_f = (view_start * fps).floor().max(0.0) as u64;
                let last_f = (view_end * fps).ceil().min(dur * fps) as u64;
                for f in first_f..=last_f {
                    let ft = (f as f64) / fps;
                    let fx = to_x(ft).round() + 0.5;
                    if fx >= RULER_PAD_X && fx <= w - RULER_PAD_X {
                        cr.move_to(fx, ruler_y - 3.0);
                        cr.line_to(fx, ruler_y);
                        let _ = cr.stroke();
                    }
                }
            }

            // Slim track strip beneath ruler baseline: trim range + played progress
            let track_top = ruler_y + 2.0;
            let track_h = (h - track_top - 2.0).max(4.0);
            let min_x = RULER_PAD_X;
            let max_x = RULER_PAD_X + usable;

            let sx_raw = to_x(s_val);
            let ex_raw = to_x(e_val);
            let px_raw = to_x(p_val.clamp(s_val, e_val));
            let sx_vis = sx_raw.clamp(min_x, max_x);
            let ex_vis = ex_raw.clamp(min_x, max_x);
            let px_vis = px_raw.clamp(min_x, max_x);

            if ex_vis > sx_vis {
                cr.set_source_rgba(accent.0, accent.1, accent.2, 0.28);
                cr.rectangle(sx_vis, track_top, ex_vis - sx_vis, track_h);
                let _ = cr.fill();
            }
            if px_vis > sx_vis {
                cr.set_source_rgba(accent.0, accent.1, accent.2, 0.75);
                cr.rectangle(sx_vis, track_top, px_vis - sx_vis, track_h);
                let _ = cr.fill();
            }

            // Trim start/end edge bars on track strip when trimmed & in view
            cr.set_source_rgba(accent.0, accent.1, accent.2, 0.95);
            if s_val > 0.05 && s_val >= view_start && s_val <= view_end {
                cr.rectangle(sx_raw - 1.0, track_top, 2.0, track_h);
                let _ = cr.fill();
            }
            if e_val < dur - 0.05 && e_val >= view_start && e_val <= view_end {
                cr.rectangle(ex_raw - 1.0, track_top, 2.0, track_h);
                let _ = cr.fill();
            }

            // Playhead: downward triangle on ruler baseline + vertical line across track
            if p_val >= view_start - 1e-4 && p_val <= view_end + 1e-4 {
                let head_x = to_x(p_val).clamp(min_x, max_x);
                let tri_half_w = 5.5;
                let tri_top_y = ruler_y - 7.5;
                let tri_tip_y = ruler_y + 1.0;

                if v.is_hovered || v.is_dragging {
                    cr.set_source_rgba(accent.0, accent.1, accent.2, 1.0);
                } else {
                    cr.set_source_rgba(fr, fg_g, fb, 0.95);
                }

                cr.move_to(head_x - tri_half_w, tri_top_y);
                cr.line_to(head_x + tri_half_w, tri_top_y);
                cr.line_to(head_x, tri_tip_y);
                cr.close_path();
                let _ = cr.fill();

                cr.set_line_width(1.5);
                cr.move_to(head_x, tri_tip_y);
                cr.line_to(head_x, h);
                let _ = cr.stroke();
            }
        });
    }

    // Track pointer hover & cursor position for anchored Ctrl+Scroll zoom
    let motion = gtk::EventControllerMotion::new();
    {
        let view = view.clone();
        let area = area.clone();
        motion.connect_enter(move |_, x, _y| {
            let mut v = view.borrow_mut();
            v.hover_x = Some(x);
            v.is_hovered = true;
            drop(v);
            area.queue_draw();
        });
    }
    {
        let view = view.clone();
        motion.connect_motion(move |_, x, _y| {
            view.borrow_mut().hover_x = Some(x);
        });
    }
    {
        let view = view.clone();
        let area = area.clone();
        motion.connect_leave(move |_| {
            let mut v = view.borrow_mut();
            v.hover_x = None;
            v.is_hovered = false;
            drop(v);
            area.queue_draw();
        });
    }
    area.add_controller(motion);

    // Strict Ctrl+Scroll zoom (anchored at cursor) + unmodified horizontal/vertical pan
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    {
        let state = state.clone();
        let view = view.clone();
        let area = area.clone();
        scroll.connect_scroll(move |ctrl, dx, dy| {
            let (dur, fps) = {
                let st = state.borrow();
                let Some(ref info) = st.media_info else {
                    return glib::Propagation::Proceed;
                };
                let fps = if info.fps.is_finite() && info.fps > 0.0 {
                    info.fps
                } else {
                    30.0
                };
                (info.duration_secs.max(0.1), fps)
            };

            let w = area.width() as f64;
            let usable = (w - RULER_PAD_X * 2.0).max(1.0);
            let mods = ctrl.current_event_state();

            if mods.contains(gdk::ModifierType::CONTROL_MASK) && dy.abs() > 0.0 {
                // Max zoom lets individual frames be ~18px apart
                let max_zoom = ((dur * fps * 18.0) / usable).max(32.0);
                let mut v = view.borrow_mut();
                let old_zoom = v.zoom.clamp(1.0, max_zoom);
                let old_view_dur = (dur / old_zoom).min(dur).max(1.0 / fps);
                let cursor_x = v.hover_x.unwrap_or(w * 0.5);
                let anchor_frac = ((cursor_x - RULER_PAD_X) / usable).clamp(0.0, 1.0);
                let anchor_ts = v.view_start + anchor_frac * old_view_dur;

                let factor = if dy < 0.0 { 1.25 } else { 1.0 / 1.25 };
                let new_zoom = (old_zoom * factor).clamp(1.0, max_zoom);
                let new_view_dur = (dur / new_zoom).min(dur).max(1.0 / fps);
                let max_start = (dur - new_view_dur).max(0.0);

                v.zoom = new_zoom;
                v.view_start = (anchor_ts - anchor_frac * new_view_dur).clamp(0.0, max_start);
                drop(v);
                area.queue_draw();
                return glib::Propagation::Stop;
            }

            // Plain wheel scroll, horizontal trackpad swipe, or Shift+Scroll pans when zoomed in
            let mut v = view.borrow_mut();
            if v.zoom <= 1.001 {
                return glib::Propagation::Proceed;
            }
            let pan_delta = if dx.abs() > 0.0 { dx } else { dy };
            if pan_delta.abs() > 0.0 {
                let view_dur = (dur / v.zoom).min(dur).max(1.0 / fps);
                let max_start = (dur - view_dur).max(0.0);
                v.view_start = (v.view_start + pan_delta * view_dur * 0.12).clamp(0.0, max_start);
                drop(v);
                area.queue_draw();
                return glib::Propagation::Stop;
            }

            glib::Propagation::Proceed
        });
    }
    area.add_controller(scroll);

    // Left-click / drag: click-to-seek and smooth drag scrubbing
    let x_to_ts = {
        let state = state.clone();
        let view = view.clone();
        let area = area.clone();
        move |x: f64| -> Option<f64> {
            let st = state.borrow();
            let info = st.media_info.as_ref()?;
            let dur = info.duration_secs.max(0.1);
            let fps = if info.fps.is_finite() && info.fps > 0.0 {
                info.fps
            } else {
                30.0
            };
            let w = area.width() as f64;
            let usable = (w - RULER_PAD_X * 2.0).max(1.0);
            let v = view.borrow();
            let view_dur = (dur / v.zoom.max(1.0)).min(dur).max(1.0 / fps);
            let view_start = v.view_start.clamp(0.0, (dur - view_dur).max(0.0));
            let frac = ((x - RULER_PAD_X) / usable).clamp(0.0, 1.0);
            Some((view_start + frac * view_dur).clamp(0.0, dur))
        }
    };

    let drag = gtk::GestureDrag::builder().button(1).build();
    {
        let scrub_adj = scrub_adj.clone();
        let view = view.clone();
        let area = area.clone();
        let x_to_ts = x_to_ts.clone();
        drag.connect_drag_begin(move |_, sx, _sy| {
            view.borrow_mut().is_dragging = true;
            if let Some(ts) = x_to_ts(sx) {
                scrub_adj.set_value(ts);
            }
            area.queue_draw();
        });
    }
    {
        let scrub_adj = scrub_adj.clone();
        drag.connect_drag_update(move |g, ox, _oy| {
            if let Some((sx, _sy)) = g.start_point()
                && let Some(ts) = x_to_ts(sx + ox)
            {
                scrub_adj.set_value(ts);
            }
        });
    }
    {
        let view = view.clone();
        let area = area.clone();
        drag.connect_drag_end(move |_, _, _| {
            view.borrow_mut().is_dragging = false;
            area.queue_draw();
        });
    }
    area.add_controller(drag);

    // Middle-mouse drag: horizontal pan when zoomed in
    let pan_drag = gtk::GestureDrag::builder().button(2).build();
    let pan_start_view = Rc::new(std::cell::Cell::new(0.0_f64));
    {
        let view = view.clone();
        let pan_start_view = pan_start_view.clone();
        pan_drag.connect_drag_begin(move |_, _, _| {
            pan_start_view.set(view.borrow().view_start);
        });
    }
    {
        let state = state.clone();
        let view = view.clone();
        let area = area.clone();
        pan_drag.connect_drag_update(move |_, ox, _| {
            let dur = match state.borrow().media_info.as_ref() {
                Some(info) => info.duration_secs.max(0.1),
                None => return,
            };
            let w = area.width() as f64;
            let usable = (w - RULER_PAD_X * 2.0).max(1.0);
            let mut v = view.borrow_mut();
            if v.zoom <= 1.001 {
                return;
            }
            let view_dur = (dur / v.zoom).min(dur);
            let max_start = (dur - view_dur).max(0.0);
            let dt = -(ox / usable) * view_dur;
            v.view_start = (pan_start_view.get() + dt).clamp(0.0, max_start);
            drop(v);
            area.queue_draw();
        });
    }
    area.add_controller(pan_drag);

    let reset_zoom_fn: Rc<dyn Fn()> = {
        let view = view.clone();
        let area = area.clone();
        Rc::new(move || {
            let mut v = view.borrow_mut();
            v.zoom = 1.0;
            v.view_start = 0.0;
            drop(v);
            area.queue_draw();
        })
    };

    let zoom_by_fn: Rc<dyn Fn(f64)> = {
        let state = state.clone();
        let view = view.clone();
        let area = area.clone();
        Rc::new(move |factor: f64| {
            let (dur, fps, preview_ts) = {
                let st = state.borrow();
                let Some(ref info) = st.media_info else {
                    return;
                };
                let fps = if info.fps.is_finite() && info.fps > 0.0 {
                    info.fps
                } else {
                    30.0
                };
                (info.duration_secs.max(0.1), fps, st.preview_time)
            };
            let usable = (area.width() as f64 - RULER_PAD_X * 2.0).max(1.0);
            let max_zoom = ((dur * fps * 18.0) / usable).max(32.0);
            let mut v = view.borrow_mut();
            let old_zoom = v.zoom.clamp(1.0, max_zoom);
            let old_view_dur = (dur / old_zoom).min(dur).max(1.0 / fps);
            let anchor_ts = preview_ts.clamp(0.0, dur);
            let anchor_frac = ((anchor_ts - v.view_start) / old_view_dur).clamp(0.0, 1.0);
            let new_zoom = (old_zoom * factor).clamp(1.0, max_zoom);
            let new_view_dur = (dur / new_zoom).min(dur).max(1.0 / fps);
            let max_start = (dur - new_view_dur).max(0.0);
            v.zoom = new_zoom;
            v.view_start = (anchor_ts - anchor_frac * new_view_dur).clamp(0.0, max_start);
            drop(v);
            area.queue_draw();
        })
    };

    TimelineScrubber {
        widget: area,
        reset_zoom_fn,
        zoom_by_fn,
    }
}
