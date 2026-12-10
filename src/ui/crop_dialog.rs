use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gdk, glib};
use libadwaita as adw;

use crate::mpv_player::MpvGlPlayer;
use crate::{AppState, DragMode, compute_crop_rect, fit_rect};

pub struct CropDialogConfig {
    pub path: PathBuf,
    pub src_w: u32,
    pub src_h: u32,
    pub cur_ts: f64,
    pub initial_norm: (f64, f64, f64, f64),
    pub refresh_crop_label: Rc<dyn Fn()>,
    pub refresh_estimates: Rc<dyn Fn()>,
}

pub fn show_crop_dialog(
    window: &adw::ApplicationWindow,
    state: &Rc<RefCell<AppState>>,
    crop_bar: &gtk::Box,
    cfg: CropDialogConfig,
) {
    let CropDialogConfig {
        path,
        src_w,
        src_h,
        cur_ts,
        initial_norm,
        refresh_crop_label,
        refresh_estimates,
    } = cfg;
    struct CropEditorState {
        norm: (f64, f64, f64, f64),
        drag_mode: DragMode,
        drag_start_img: (f64, f64),
        drag_orig_norm: (f64, f64, f64, f64),
    }

    let ed_state = Rc::new(RefCell::new(CropEditorState {
        norm: initial_norm,
        drag_mode: DragMode::None,
        drag_start_img: (0.0, 0.0),
        drag_orig_norm: initial_norm,
    }));

    let crop_win = adw::Window::builder()
        .transient_for(window)
        .modal(true)
        .title("Crop Video")
        .default_width(760)
        .default_height(560)
        .build();

    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let cancel_crop_btn = gtk::Button::builder().label("Cancel").build();
    let confirm_crop_btn = gtk::Button::builder()
        .label("Confirm Crop")
        .css_classes(["suggested-action"])
        .build();
    header.pack_start(&cancel_crop_btn);
    header.pack_end(&confirm_crop_btn);

    let crop_mpv = MpvGlPlayer::new();
    crop_mpv.load(&path);
    crop_mpv.seek(cur_ts, true);

    let editor_area = gtk::DrawingArea::builder()
        .vexpand(true)
        .hexpand(true)
        .build();

    let editor_overlay = gtk::Overlay::builder()
        .vexpand(true)
        .hexpand(true)
        .overflow(gtk::Overflow::Hidden)
        .build();
    editor_overlay.add_css_class("preview-frame");
    editor_overlay.add_css_class("card");
    editor_overlay.set_child(Some(crop_mpv.widget()));
    editor_overlay.add_overlay(&editor_area);

    let ed_label = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .hexpand(true)
        .css_classes(["caption", "dim-label"])
        .build();
    let ed_reset_btn = gtk::Button::builder()
        .label("Reset")
        .icon_name("fluent-replay-symbolic")
        .css_classes(["flat"])
        .build();

    let update_ed_label = {
        let ed_state = ed_state.clone();
        let ed_label = ed_label.clone();
        move || {
            let (nx0, ny0, nx1, ny1) = ed_state.borrow().norm;
            let full = nx0 <= 0.002 && ny0 <= 0.002 && nx1 >= 0.998 && ny1 >= 0.998;
            if full {
                ed_label.set_label(&format!("Full Frame ({src_w}×{src_h})"));
            } else {
                let x = ((nx0 * src_w as f64).round() as u32 / 2) * 2;
                let y = ((ny0 * src_h as f64).round() as u32 / 2) * 2;
                let cw = (((nx1 - nx0) * src_w as f64).round() as u32 / 2 * 2).max(2);
                let ch = (((ny1 - ny0) * src_h as f64).round() as u32 / 2 * 2).max(2);
                ed_label.set_label(&format!("{cw}×{ch} at ({x}, {y})"));
            }
        }
    };
    update_ed_label();

    // Draw transparent interactive crop overlay over the GLArea frame
    {
        let ed_state = ed_state.clone();
        editor_area.set_draw_func(move |_area, cr, width, height| {
            let w = width as f64;
            let h = height as f64;
            if src_w == 0 || src_h == 0 {
                return;
            }

            let ed = ed_state.borrow();
            let rect = fit_rect(w, h, src_w as f64, src_h as f64);
            let (nx0, ny0, nx1, ny1) = ed.norm;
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

            let r = 6.0;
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

    // Drag gestures inside the crop editor
    let ed_drag = gtk::GestureDrag::new();
    {
        let ed_state = ed_state.clone();
        let editor_area = editor_area.clone();
        ed_drag.connect_drag_begin(move |_g, sx, sy| {
            let w = editor_area.width() as f64;
            let h = editor_area.height() as f64;
            if src_w == 0 || src_h == 0 {
                return;
            }
            let mut ed = ed_state.borrow_mut();
            let rect = fit_rect(w, h, src_w as f64, src_h as f64);
            let ix = ((sx - rect.0) / rect.2).clamp(0.0, 1.0);
            let iy = ((sy - rect.1) / rect.3).clamp(0.0, 1.0);

            let (nx0, ny0, nx1, ny1) = ed.norm;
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

            ed.drag_mode = mode;
            ed.drag_start_img = (ix, iy);
            ed.drag_orig_norm = ed.norm;
        });
    }
    {
        let ed_state = ed_state.clone();
        let editor_area = editor_area.clone();
        let update_ed_label = update_ed_label.clone();
        ed_drag.connect_drag_update(move |g, ox, oy| {
            let Some((sx, sy)) = g.start_point() else {
                return;
            };
            let w = editor_area.width() as f64;
            let h = editor_area.height() as f64;
            if src_w == 0 || src_h == 0 {
                return;
            }
            {
                let mut ed = ed_state.borrow_mut();
                if ed.drag_mode == DragMode::None {
                    return;
                }
                let rect = fit_rect(w, h, src_w as f64, src_h as f64);
                let cur_x = ((sx + ox - rect.0) / rect.2).clamp(0.0, 1.0);
                let cur_y = ((sy + oy - rect.1) / rect.3).clamp(0.0, 1.0);
                let (dx, dy) = (cur_x - ed.drag_start_img.0, cur_y - ed.drag_start_img.1);
                let (ox0, oy0, ox1, oy1) = ed.drag_orig_norm;
                let min_span = 0.05;

                match ed.drag_mode {
                    DragMode::Move => {
                        let bw = ox1 - ox0;
                        let bh = oy1 - oy0;
                        let nx0 = (ox0 + dx).clamp(0.0, 1.0 - bw);
                        let ny0 = (oy0 + dy).clamp(0.0, 1.0 - bh);
                        ed.norm = (nx0, ny0, nx0 + bw, ny0 + bh);
                    }
                    DragMode::TopLeft => {
                        ed.norm = (
                            cur_x.min(ox1 - min_span),
                            cur_y.min(oy1 - min_span),
                            ox1,
                            oy1,
                        );
                    }
                    DragMode::TopRight => {
                        ed.norm = (
                            ox0,
                            cur_y.min(oy1 - min_span),
                            cur_x.max(ox0 + min_span),
                            oy1,
                        );
                    }
                    DragMode::BottomLeft => {
                        ed.norm = (
                            cur_x.min(ox1 - min_span),
                            oy0,
                            ox1,
                            cur_y.max(oy0 + min_span),
                        );
                    }
                    DragMode::BottomRight => {
                        ed.norm = (
                            ox0,
                            oy0,
                            cur_x.max(ox0 + min_span),
                            cur_y.max(oy0 + min_span),
                        );
                    }
                    DragMode::NewRect => {
                        let (sx0, sy0) = ed.drag_start_img;
                        let nx0 = sx0.min(cur_x);
                        let ny0 = sy0.min(cur_y);
                        let nx1 = sx0.max(cur_x).max(nx0 + min_span).min(1.0);
                        let ny1 = sy0.max(cur_y).max(ny0 + min_span).min(1.0);
                        ed.norm = (nx0, ny0, nx1, ny1);
                    }
                    DragMode::None => {}
                }
            }
            editor_area.queue_draw();
            update_ed_label();
        });
    }
    {
        let ed_state = ed_state.clone();
        ed_drag.connect_drag_end(move |_, _, _| {
            ed_state.borrow_mut().drag_mode = DragMode::None;
        });
    }
    editor_area.add_controller(ed_drag);

    {
        let ed_state = ed_state.clone();
        let editor_area = editor_area.clone();
        let update_ed_label = update_ed_label.clone();
        ed_reset_btn.connect_clicked(move |_| {
            ed_state.borrow_mut().norm = (0.0, 0.0, 1.0, 1.0);
            editor_area.queue_draw();
            update_ed_label();
        });
    }

    {
        let crop_win = crop_win.clone();
        cancel_crop_btn.connect_clicked(move |_| {
            crop_win.close();
        });
    }

    {
        let state = state.clone();
        let ed_state = ed_state.clone();
        let crop_win = crop_win.clone();
        let crop_bar = crop_bar.clone();
        confirm_crop_btn.connect_clicked(move |_| {
            let norm = ed_state.borrow().norm;
            let is_full =
                norm.0 <= 0.002 && norm.1 <= 0.002 && norm.2 >= 0.998 && norm.3 >= 0.998;
            {
                let mut st = state.borrow_mut();
                if is_full {
                    st.crop.enabled = false;
                    st.crop.norm = (0.0, 0.0, 1.0, 1.0);
                } else {
                    st.crop.enabled = true;
                    st.crop.norm = norm;
                }
                crop_bar.set_visible(st.crop.enabled);
                let crop_tuple =
                    compute_crop_rect(&st).map(|c| (c.width, c.height, c.x, c.y));
                if let Some(ref mpv) = st.mpv_gl {
                    mpv.set_crop(crop_tuple);
                }
            }
            refresh_crop_label();
            refresh_estimates();
            crop_win.close();
        });
    }

    {
        let ed_state = ed_state.clone();
        let editor_area = editor_area.clone();
        let update_ed_label = update_ed_label.clone();
        let crop_win_c = crop_win.clone();
        let key_ctrl = gtk::EventControllerKey::builder()
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        key_ctrl.connect_key_pressed(move |_, key, _, state_mods| {
            if key == gdk::Key::Escape {
                crop_win_c.close();
                return glib::Propagation::Stop;
            }
            let (dx_dir, dy_dir) = match key {
                gdk::Key::Left => (-1.0, 0.0),
                gdk::Key::Right => (1.0, 0.0),
                gdk::Key::Up => (0.0, -1.0),
                gdk::Key::Down => (0.0, 1.0),
                _ => return glib::Propagation::Proceed,
            };
            if src_w == 0 || src_h == 0 {
                return glib::Propagation::Proceed;
            }
            let step_px = if state_mods.contains(gdk::ModifierType::SHIFT_MASK) {
                20.0
            } else {
                2.0
            };
            let dx = dx_dir * (step_px / src_w as f64);
            let dy = dy_dir * (step_px / src_h as f64);
            let moved = {
                let mut ed = ed_state.borrow_mut();
                let (ox0, oy0, ox1, oy1) = ed.norm;
                let bw = ox1 - ox0;
                let bh = oy1 - oy0;
                if bw >= 0.998 && bh >= 0.998 {
                    false
                } else {
                    let nx0 = (ox0 + dx).clamp(0.0, (1.0 - bw).max(0.0));
                    let ny0 = (oy0 + dy).clamp(0.0, (1.0 - bh).max(0.0));
                    ed.norm = (nx0, ny0, nx0 + bw, ny0 + bh);
                    true
                }
            };
            if moved {
                editor_area.queue_draw();
                update_ed_label();
            }
            glib::Propagation::Stop
        });
        crop_win.add_controller(key_ctrl);
    }

    let bottom_bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .build();
    bottom_bar.append(&ed_label);
    bottom_bar.append(&ed_reset_btn);

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(14)
        .margin_end(14)
        .build();
    content.append(&editor_overlay);
    content.append(&bottom_bar);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));

    crop_win.set_content(Some(&toolbar));
    crop_win.present();
}
