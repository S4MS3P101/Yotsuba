use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk4 as gtk;
use gtk4::{gdk, glib};
use libadwaita as adw;

use crate::AppState;

pub fn show_log_dialog(
    window: &adw::ApplicationWindow,
    toast_overlay: &adw::ToastOverlay,
    state: &Rc<RefCell<AppState>>,
) {
    let log_win = adw::Window::builder()
        .transient_for(window)
        .title("Encoding Log")
        .default_width(740)
        .default_height(480)
        .build();

    let header = adw::HeaderBar::new();
    let copy_btn = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text("Copy log")
        .build();
    header.pack_start(&copy_btn);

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

    let buf = tv.buffer();
    {
        let mut st = state.borrow_mut();
        if st.encode_log.is_empty() {
            buf.set_text("No encoding log yet. Click Convert to start encoding.");
        } else {
            buf.set_text(&st.encode_log);
        }
        st.log_buffer = Some(buf.clone());
    }

    let scroll = gtk::ScrolledWindow::builder()
        .child(&tv)
        .vexpand(true)
        .hexpand(true)
        .build();

    // Auto-scroll to bottom when new log lines arrive
    {
        let scroll = scroll.clone();
        buf.connect_changed(move |_| {
            let vadj = scroll.vadjustment();
            let upper = (vadj.upper() - vadj.page_size()).max(0.0);
            vadj.set_value(upper);
        });
    }

    {
        let state = state.clone();
        let toast_overlay = toast_overlay.clone();
        copy_btn.connect_clicked(move |_| {
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&state.borrow().encode_log);
                toast_overlay.add_toast(adw::Toast::new("Encoding log copied"));
            }
        });
    }

    {
        let state = state.clone();
        log_win.connect_close_request(move |_| {
            state.borrow_mut().log_buffer = None;
            glib::Propagation::Proceed
        });
    }

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&scroll));
    log_win.set_content(Some(&toolbar));
    log_win.present();
}
