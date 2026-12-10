use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::os::raw::{c_char, c_double, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::mpv_ffi::*;

static NEXT_GL_ID: AtomicUsize = AtomicUsize::new(1);

thread_local! {
    static GL_AREA_REGISTRY: RefCell<HashMap<usize, glib::WeakRef<gtk::GLArea>>> =
        RefCell::new(HashMap::new());
}

unsafe extern "C" fn get_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    let p = unsafe { eglGetProcAddress(name) };
    if !p.is_null() {
        return p;
    }
    unsafe { dlsym(ptr::null_mut(), name) }
}

unsafe extern "C" fn on_mpv_render_update(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let (id, queued) = unsafe { &*(ctx as *const (usize, Arc<AtomicBool>)) };
    if queued.swap(true, Ordering::AcqRel) {
        return;
    }
    let id = *id;
    let queued = queued.clone();
    glib::MainContext::default().invoke(move || {
        queued.store(false, Ordering::Release);
        GL_AREA_REGISTRY.with(|reg| {
            if let Some(area) = reg.borrow().get(&id).and_then(|w| w.upgrade()) {
                area.queue_render();
            }
        });
    });
}

struct MpvGlInner {
    id: usize,
    mpv: *mut MpvHandle,
    rctx: *mut MpvRenderContext,
    update_ctx_ptr: *const (usize, Arc<AtomicBool>),
    is_playing: bool,
    play_end: f64,
    seek_in_flight: bool,
    pending_seek: Option<(f64, bool)>,
    pending_load: Option<PathBuf>,
    pending_crop: Option<(u32, u32, u32, u32)>,
    pending_brightness: Option<f64>,
    pending_play: Option<(f64, f64, bool, bool)>,
}

impl MpvGlInner {
    fn cleanup(&mut self) {
        GL_AREA_REGISTRY.with(|reg| {
            reg.borrow_mut().remove(&self.id);
        });
        unsafe {
            if !self.rctx.is_null() {
                mpv_render_context_set_update_callback(self.rctx, None, ptr::null_mut());
                mpv_render_context_free(self.rctx);
                self.rctx = ptr::null_mut();
            }
            if !self.mpv.is_null() {
                mpv_terminate_destroy(self.mpv);
                self.mpv = ptr::null_mut();
            }
            if !self.update_ctx_ptr.is_null() {
                drop(Box::from_raw(self.update_ctx_ptr.cast_mut()));
                self.update_ctx_ptr = ptr::null();
            }
        }
    }
}

impl Drop for MpvGlInner {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub struct MpvPollResult {
    pub time_pos: Option<f64>,
    pub playback_ended: bool,
}

#[derive(Clone)]
pub struct MpvGlPlayer {
    gl_area: gtk::GLArea,
    inner: Rc<RefCell<MpvGlInner>>,
}

impl MpvGlPlayer {
    pub fn new() -> Self {
        let gl_area = gtk::GLArea::builder()
            .auto_render(false)
            .vexpand(true)
            .hexpand(true)
            .height_request(240)
            .overflow(gtk::Overflow::Hidden)
            .build();
        gl_area.add_css_class("preview-frame");
        gl_area.add_css_class("card");

        let id = NEXT_GL_ID.fetch_add(1, Ordering::Relaxed);
        let render_queued = Arc::new(AtomicBool::new(false));
        GL_AREA_REGISTRY.with(|reg| {
            reg.borrow_mut().insert(id, gl_area.downgrade());
        });

        let inner = Rc::new(RefCell::new(MpvGlInner {
            id,
            mpv: ptr::null_mut(),
            rctx: ptr::null_mut(),
            update_ctx_ptr: ptr::null(),
            is_playing: false,
            play_end: f64::MAX,
            seek_in_flight: false,
            pending_seek: None,
            pending_load: None,
            pending_crop: None,
            pending_brightness: None,
            pending_play: None,
        }));

        {
            let inner = inner.clone();
            gl_area.connect_realize(move |area| {
                area.make_current();
                if area.error().is_some() {
                    return;
                }

                unsafe {
                    setlocale(LC_NUMERIC, c"C".as_ptr());
                    let mpv = mpv_create();
                    if mpv.is_null() {
                        return;
                    }

                    set_opt(mpv, "vo", "libmpv");
                    set_opt(mpv, "pause", "yes");
                    set_opt(mpv, "mute", "yes");
                    set_opt(mpv, "hwdec", "auto-safe");
                    set_opt(mpv, "hwdec-codecs", "all");
                    set_opt(mpv, "vd-lavc-threads", "0");
                    set_opt(mpv, "vd-lavc-fast", "yes");
                    set_opt(mpv, "vd-lavc-dr", "yes");
                    set_opt(mpv, "sws-fast", "yes");
                    set_opt(mpv, "deband", "no");
                    set_opt(mpv, "interpolation", "no");
                    set_opt(mpv, "framedrop", "vo");
                    set_opt(mpv, "video-sync", "audio");
                    set_opt(mpv, "scale", "bilinear");
                    set_opt(mpv, "dscale", "bilinear");
                    set_opt(mpv, "cscale", "bilinear");
                    set_opt(mpv, "dither-depth", "no");
                    set_opt(mpv, "correct-downscaling", "no");
                    set_opt(mpv, "linear-downscaling", "no");
                    set_opt(mpv, "keep-open", "yes");
                    set_opt(mpv, "hr-seek", "always");
                    set_opt(mpv, "hr-seek-framedrop", "yes");
                    set_opt(mpv, "audio-stream-silence", "yes");
                    set_opt(mpv, "tone-mapping", "bt.2390");
                    set_opt(mpv, "cache", "yes");
                    set_opt(mpv, "demuxer-seekable-cache", "yes");
                    set_opt(mpv, "demuxer-max-bytes", "64MiB");
                    set_opt(mpv, "demuxer-max-back-bytes", "32MiB");
                    set_opt(mpv, "demuxer-readahead-secs", "2");

                    let pending_play = inner.borrow_mut().pending_play.take();
                    let pending_seek_start = inner.borrow().pending_seek.map(|(ts, _)| ts);
                    if let Some((start, end, audio, subs)) = pending_play {
                        set_opt(mpv, "hr-seek", "always");
                        set_opt(mpv, "hr-seek-framedrop", "yes");
                        set_opt(mpv, "start", &format!("{:.6}", start.max(0.0)));
                        set_opt(mpv, "end", &format!("{:.6}", end.max(0.1)));
                        set_opt(mpv, "pause", "no");
                        set_opt(mpv, "mute", if audio { "no" } else { "yes" });
                        set_opt(mpv, "sid", if subs { "auto" } else { "no" });
                    } else if let Some(ts) = pending_seek_start {
                        set_opt(mpv, "hr-seek", "always");
                        set_opt(mpv, "hr-seek-framedrop", "yes");
                        set_opt(mpv, "start", &format!("{:.6}", ts.max(0.0)));
                        inner.borrow_mut().pending_seek = None;
                    }

                    if mpv_initialize(mpv) < 0 {
                        mpv_terminate_destroy(mpv);
                        return;
                    }

                    let api_gl = c"opengl";
                    let mut gl_init = MpvOpenGlInitParams {
                        get_proc_address: Some(get_proc_address),
                        get_proc_address_ctx: ptr::null_mut(),
                    };
                    let mut params = [
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_API_TYPE,
                            data: api_gl.as_ptr() as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                            data: (&mut gl_init as *mut MpvOpenGlInitParams) as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_INVALID,
                            data: ptr::null_mut(),
                        },
                    ];

                    let mut rctx: *mut MpvRenderContext = ptr::null_mut();
                    if mpv_render_context_create(&mut rctx, mpv, params.as_mut_ptr()) < 0
                        || rctx.is_null()
                    {
                        mpv_terminate_destroy(mpv);
                        return;
                    }

                    let update_ctx = Box::into_raw(Box::new((id, render_queued.clone())));
                    mpv_render_context_set_update_callback(
                        rctx,
                        Some(on_mpv_render_update),
                        update_ctx as *mut c_void,
                    );

                    let mut st = inner.borrow_mut();
                    st.mpv = mpv;
                    st.rctx = rctx;
                    st.update_ctx_ptr = update_ctx;

                    if let Some((_start, end, _audio, _subs)) = pending_play {
                        st.play_end = end.max(0.1);
                        st.is_playing = true;
                    }
                    if let Some(crop) = st.pending_crop.take() {
                        apply_crop_prop(mpv, Some(crop));
                    }
                    if let Some(b) = st.pending_brightness.take() {
                        let val = format!("{:.1}", b.clamp(-1.0, 1.0) * 50.0);
                        set_prop(mpv, "gamma", &val);
                    }
                    if let Some(path) = st.pending_load.take() {
                        let p = path.to_string_lossy();
                        let _ = run_cmd_async(mpv, &["loadfile", &p, "replace"]);
                    }
                }
            });
        }

        {
            let inner = inner.clone();
            gl_area.connect_render(move |area, _ctx| {
                let st = inner.borrow();
                if st.rctx.is_null() {
                    return glib::Propagation::Proceed;
                }
                let scale = area.scale_factor();
                let w = (area.width() * scale).max(1);
                let h = (area.height() * scale).max(1);

                unsafe {
                    mpv_render_context_update(st.rctx);
                    let mut fbo: c_int = 0;
                    glGetIntegerv(GL_FRAMEBUFFER_BINDING, &mut fbo);
                    let mut fbo_param = MpvOpenGlFbo {
                        fbo,
                        w,
                        h,
                        internal_format: GL_RGBA8,
                    };
                    let mut flip_y: c_int = 1;
                    let mut params = [
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                            data: (&mut fbo_param as *mut MpvOpenGlFbo) as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_FLIP_Y,
                            data: (&mut flip_y as *mut c_int) as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_INVALID,
                            data: ptr::null_mut(),
                        },
                    ];
                    mpv_render_context_render(st.rctx, params.as_mut_ptr());
                }
                glib::Propagation::Stop
            });
        }

        {
            let inner = inner.clone();
            gl_area.connect_unrealize(move |area| {
                area.make_current();
                inner.borrow_mut().cleanup();
            });
        }

        Self { gl_area, inner }
    }

    pub fn widget(&self) -> &gtk::GLArea {
        &self.gl_area
    }

    pub fn is_ready(&self) -> bool {
        !self.inner.borrow().mpv.is_null()
    }

    pub fn load(&self, path: &Path) {
        let mut st = self.inner.borrow_mut();
        st.is_playing = false;
        st.seek_in_flight = false;
        st.pending_seek = None;
        if st.mpv.is_null() {
            st.pending_load = Some(path.to_path_buf());
            return;
        }
        unsafe {
            set_prop(st.mpv, "pause", "yes");
            set_prop(st.mpv, "mute", "yes");
            let p = path.to_string_lossy();
            let _ = run_cmd_async(st.mpv, &["loadfile", &p, "replace"]);
        }
    }

    pub fn seek(&self, ts: f64, exact: bool) {
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            st.pending_seek = Some((ts.max(0.0), exact));
            return;
        }
        if st.is_playing {
            st.is_playing = false;
            unsafe {
                set_prop(st.mpv, "pause", "yes");
                set_prop(st.mpv, "mute", "yes");
            }
        }
        if st.seek_in_flight {
            st.pending_seek = Some((ts.max(0.0), exact));
            return;
        }
        st.seek_in_flight = true;
        st.pending_seek = None;
        dispatch_seek_async(st.mpv, ts, exact);
    }

    pub fn frame_step(&self, forward: bool) {
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            return;
        }
        if st.is_playing {
            st.is_playing = false;
            unsafe {
                set_prop(st.mpv, "pause", "yes");
                set_prop(st.mpv, "mute", "yes");
            }
        }
        let cmd = if forward {
            "frame-step"
        } else {
            "frame-back-step"
        };
        unsafe {
            let _ = run_cmd_async(st.mpv, &[cmd]);
        }
    }

    pub fn set_crop(&self, crop: Option<(u32, u32, u32, u32)>) {
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            st.pending_crop = crop;
            return;
        }
        unsafe {
            apply_crop_prop(st.mpv, crop);
        }
        self.gl_area.queue_render();
    }

    pub fn set_brightness(&self, brightness: f64) {
        let clamped = brightness.clamp(-1.0, 1.0);
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            st.pending_brightness = Some(clamped);
            return;
        }
        let val = format!("{:.1}", clamped * 50.0);
        unsafe {
            set_prop(st.mpv, "gamma", &val);
        }
        self.gl_area.queue_render();
    }

    pub fn play(&self, start: f64, end: f64, include_audio: bool, include_subtitles: bool) {
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            st.pending_play = Some((
                start.max(0.0),
                end.max(0.1),
                include_audio,
                include_subtitles,
            ));
            return;
        }
        st.play_end = end.max(0.1);
        st.is_playing = true;
        st.seek_in_flight = false;
        st.pending_seek = None;
        let target_start = start.max(0.0);
        unsafe {
            set_prop(st.mpv, "hr-seek", "always");
            set_prop(st.mpv, "hr-seek-framedrop", "yes");
            set_prop(st.mpv, "mute", if include_audio { "no" } else { "yes" });
            set_prop(st.mpv, "sid", if include_subtitles { "auto" } else { "no" });
            let already_there = get_time_pos(st.mpv)
                .map(|cur| (cur - target_start).abs() < 0.015)
                .unwrap_or(false);
            if !already_there {
                set_prop(st.mpv, "pause", "yes");
                let ts_str = format!("{:.6}", target_start);
                let _ = run_cmd_async(st.mpv, &["seek", &ts_str, "absolute+exact"]);
            }
            set_prop(st.mpv, "pause", "no");
        }
    }

    pub fn is_playing(&self) -> bool {
        self.inner.borrow().is_playing
    }

    pub fn pause(&self) {
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            return;
        }
        st.is_playing = false;
        unsafe {
            set_prop(st.mpv, "pause", "yes");
            set_prop(st.mpv, "mute", "yes");
        }
    }

    pub fn poll_events(&self, query_time: bool) -> MpvPollResult {
        let mut st = self.inner.borrow_mut();
        if st.mpv.is_null() {
            return MpvPollResult {
                time_pos: None,
                playback_ended: false,
            };
        }

        // Skip mpv core locking completely when paused and idle
        if !st.is_playing && !st.seek_in_flight && !query_time {
            return MpvPollResult {
                time_pos: None,
                playback_ended: false,
            };
        }

        let mut ended = false;
        unsafe {
            loop {
                let ev = mpv_wait_event(st.mpv, 0.0);
                if ev.is_null() || (*ev).event_id == MPV_EVENT_NONE {
                    break;
                }
                let eid = (*ev).event_id;
                if eid == MPV_EVENT_END_FILE {
                    ended = true;
                } else if eid == MPV_EVENT_COMMAND_REPLY && (*ev).reply_userdata == SEEK_REPLY_ID {
                    st.seek_in_flight = false;
                }
            }
        }

        if !st.seek_in_flight
            && let Some((next_ts, next_exact)) = st.pending_seek.take()
        {
            st.seek_in_flight = true;
            dispatch_seek_async(st.mpv, next_ts, next_exact);
        }

        let tpos = if st.is_playing || query_time {
            unsafe { get_time_pos(st.mpv) }
        } else {
            None
        };
        if st.is_playing {
            if let Some(t) = tpos
                && t >= st.play_end
            {
                ended = true;
            }
            if ended {
                st.is_playing = false;
                unsafe {
                    set_prop(st.mpv, "pause", "yes");
                    set_prop(st.mpv, "mute", "yes");
                }
            }
        }

        MpvPollResult {
            time_pos: tpos,
            playback_ended: ended,
        }
    }
}

fn with_cstr_args<F: FnOnce(&mut [*const c_char]) -> bool>(args: &[&str], f: F) -> bool {
    let cstrings: Vec<CString> = match args.iter().map(|s| CString::new(*s)).collect() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(ptr::null());
    f(&mut ptrs)
}

fn dispatch_seek_async(mpv: *mut MpvHandle, ts: f64, exact: bool) {
    let ts_str = format!("{:.6}", ts.max(0.0));
    let mode = if exact {
        "absolute+exact"
    } else {
        "absolute+keyframes"
    };
    with_cstr_args(&["seek", &ts_str, mode], |ptrs| unsafe {
        mpv_command_async(mpv, SEEK_REPLY_ID, ptrs.as_mut_ptr()) >= 0
    });
}

unsafe fn apply_crop_prop(mpv: *mut MpvHandle, crop: Option<(u32, u32, u32, u32)>) {
    match crop {
        Some((cw, ch, cx, cy)) if cw > 0 && ch > 0 => {
            let val = format!("{cw}x{ch}+{cx}+{cy}");
            unsafe { set_prop(mpv, "video-crop", &val) };
        }
        _ => {
            unsafe { set_prop(mpv, "video-crop", "") };
        }
    }
}

unsafe fn set_opt(mpv: *mut MpvHandle, key: &str, val: &str) {
    if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(val)) {
        unsafe {
            mpv_set_option_string(mpv, k.as_ptr(), v.as_ptr());
        }
    }
}

unsafe fn set_prop(mpv: *mut MpvHandle, key: &str, val: &str) {
    if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(val)) {
        unsafe {
            mpv_set_property_string(mpv, k.as_ptr(), v.as_ptr());
        }
    }
}

unsafe fn get_time_pos(mpv: *mut MpvHandle) -> Option<f64> {
    let mut val: c_double = 0.0;
    let key = c"time-pos";
    let rc = unsafe {
        mpv_get_property(
            mpv,
            key.as_ptr(),
            MPV_FORMAT_DOUBLE,
            (&mut val as *mut c_double) as *mut c_void,
        )
    };
    if rc >= 0 && val.is_finite() {
        Some(val)
    } else {
        None
    }
}

unsafe fn run_cmd(mpv: *mut MpvHandle, args: &[&str]) -> bool {
    with_cstr_args(args, |ptrs| unsafe { mpv_command(mpv, ptrs.as_mut_ptr()) >= 0 })
}

unsafe fn run_cmd_async(mpv: *mut MpvHandle, args: &[&str]) -> bool {
    with_cstr_args(args, |ptrs| unsafe {
        mpv_command_async(mpv, 0, ptrs.as_mut_ptr()) >= 0
    })
}

pub struct MpvEncodeConfig<'a> {
    pub input_path: &'a Path,
    pub start_secs: f64,
    pub end_secs: f64,
    pub width: i32,
    pub height: i32,
    pub crop: Option<(u32, u32, u32, u32)>,
    pub brightness: f64,
    pub include_subtitles: bool,
}

struct OffscreenEglGuard {
    dpy: *mut c_void,
    surf: *mut c_void,
    ctx: *mut c_void,
    fbo: c_uint,
    rbo: c_uint,
    rctx: *mut MpvRenderContext,
    mpv: *mut MpvHandle,
    flag_ptr: *const AtomicBool,
}

impl Drop for OffscreenEglGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.dpy.is_null() && !self.ctx.is_null() && !self.surf.is_null() {
                eglMakeCurrent(self.dpy, self.surf, self.surf, self.ctx);
            }
            if !self.rctx.is_null() {
                mpv_render_context_set_update_callback(self.rctx, None, ptr::null_mut());
                mpv_render_context_free(self.rctx);
            }
            if !self.mpv.is_null() {
                mpv_terminate_destroy(self.mpv);
            }
            if !self.flag_ptr.is_null() {
                drop(Arc::from_raw(self.flag_ptr));
            }
            if self.fbo != 0 {
                glDeleteFramebuffers(1, &self.fbo);
            }
            if self.rbo != 0 {
                glDeleteRenderbuffers(1, &self.rbo);
            }
            if !self.dpy.is_null() {
                eglMakeCurrent(self.dpy, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
                if !self.ctx.is_null() {
                    eglDestroyContext(self.dpy, self.ctx);
                }
                if !self.surf.is_null() {
                    eglDestroySurface(self.dpy, self.surf);
                }
                eglTerminate(self.dpy);
            }
        }
    }
}

unsafe extern "C" fn on_offscreen_update(ctx: *mut c_void) {
    if !ctx.is_null() {
        let flag = unsafe { &*(ctx as *const AtomicBool) };
        flag.store(true, Ordering::Release);
    }
}

unsafe fn init_offscreen_egl() -> Option<OffscreenEglGuard> {
    unsafe {
        let dpy = eglGetDisplay(ptr::null_mut());
        if dpy.is_null() || eglInitialize(dpy, ptr::null_mut(), ptr::null_mut()) == 0 {
            return None;
        }

        let mut guard = OffscreenEglGuard {
            dpy,
            surf: ptr::null_mut(),
            ctx: ptr::null_mut(),
            fbo: 0,
            rbo: 0,
            rctx: ptr::null_mut(),
            mpv: ptr::null_mut(),
            flag_ptr: ptr::null(),
        };

        if eglBindAPI(EGL_OPENGL_API) == 0 {
            return None;
        }

        let cfg_attribs = [
            EGL_SURFACE_TYPE,
            EGL_PBUFFER_BIT,
            EGL_RENDERABLE_TYPE,
            EGL_OPENGL_BIT,
            EGL_RED_SIZE,
            8,
            EGL_GREEN_SIZE,
            8,
            EGL_BLUE_SIZE,
            8,
            EGL_ALPHA_SIZE,
            8,
            EGL_NONE,
        ];
        let mut egl_cfg: *mut c_void = ptr::null_mut();
        let mut num_cfg: c_int = 0;
        if eglChooseConfig(dpy, cfg_attribs.as_ptr(), &mut egl_cfg, 1, &mut num_cfg) == 0
            || num_cfg == 0
            || egl_cfg.is_null()
        {
            return None;
        }

        let pbuf_attribs = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
        let surf = eglCreatePbufferSurface(dpy, egl_cfg, pbuf_attribs.as_ptr());
        if surf.is_null() {
            return None;
        }
        guard.surf = surf;

        let ctx_attribs = [EGL_NONE];
        let ctx = eglCreateContext(dpy, egl_cfg, ptr::null_mut(), ctx_attribs.as_ptr());
        if ctx.is_null() {
            return None;
        }
        guard.ctx = ctx;

        if eglMakeCurrent(dpy, surf, surf, ctx) == 0 {
            return None;
        }

        Some(guard)
    }
}

unsafe fn create_offscreen_fbo(guard: &mut OffscreenEglGuard, width: c_int, height: c_int) -> bool {
    unsafe {
        let mut fbo: c_uint = 0;
        let mut rbo: c_uint = 0;
        glGenFramebuffers(1, &mut fbo);
        glGenRenderbuffers(1, &mut rbo);
        if fbo == 0 || rbo == 0 {
            return false;
        }
        guard.fbo = fbo;
        guard.rbo = rbo;

        glBindRenderbuffer(GL_RENDERBUFFER, rbo);
        glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8 as c_uint, width, height);
        glBindFramebuffer(GL_FRAMEBUFFER, fbo);
        glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, rbo);
        true
    }
}

const MPV_RENDER_UPDATE_FRAME: u64 = 1;

unsafe fn setup_offscreen_mpv(
    guard: &mut OffscreenEglGuard,
    cfg: &MpvEncodeConfig<'_>,
    cancel_flag: &AtomicBool,
) -> Result<Option<Arc<AtomicBool>>, String> {
    unsafe {
        let mpv = mpv_create();
        if mpv.is_null() {
            return Ok(None);
        }
        guard.mpv = mpv;

        set_opt(mpv, "vo", "libmpv");
        set_opt(mpv, "pause", "yes");
        set_opt(mpv, "mute", "yes");
        set_opt(mpv, "audio", "no");
        set_opt(mpv, "hwdec", "auto-safe");
        set_opt(mpv, "vd-lavc-threads", "0");
        set_opt(mpv, "keep-open", "yes");
        set_opt(mpv, "tone-mapping", "bt.2390");
        set_opt(
            mpv,
            "sid",
            if cfg.include_subtitles { "auto" } else { "no" },
        );
        set_opt(mpv, "start", &format!("{:.3}", cfg.start_secs.max(0.0)));
        if cfg.brightness.abs() > 0.005 {
            let val = format!("{:.1}", cfg.brightness.clamp(-1.0, 1.0) * 50.0);
            set_opt(mpv, "gamma", &val);
        }

        if mpv_initialize(mpv) < 0 {
            return Ok(None);
        }

        if let Some((cw, ch, cx, cy)) = cfg.crop
            && cw > 0
            && ch > 0
        {
            apply_crop_prop(mpv, Some((cw, ch, cx, cy)));
        }

        let api_gl = c"opengl";
        let mut gl_init = MpvOpenGlInitParams {
            get_proc_address: Some(get_proc_address),
            get_proc_address_ctx: ptr::null_mut(),
        };
        let mut init_params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_gl.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut gl_init as *mut MpvOpenGlInitParams) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        let mut rctx: *mut MpvRenderContext = ptr::null_mut();
        if mpv_render_context_create(&mut rctx, mpv, init_params.as_mut_ptr()) < 0 || rctx.is_null()
        {
            return Ok(None);
        }
        guard.rctx = rctx;

        let update_flag = Arc::new(AtomicBool::new(false));
        let flag_ptr = Arc::into_raw(update_flag.clone());
        guard.flag_ptr = flag_ptr;
        mpv_render_context_set_update_callback(
            rctx,
            Some(on_offscreen_update),
            flag_ptr as *mut c_void,
        );

        let path_str = cfg.input_path.to_string_lossy();
        if !run_cmd(mpv, &["loadfile", &path_str, "replace"]) {
            return Err("mpv failed to load input file".to_string());
        }

        let load_deadline = Instant::now() + Duration::from_secs(10);
        let mut loaded = false;
        while Instant::now() < load_deadline {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string());
            }
            let ev = mpv_wait_event(mpv, 0.02);
            if !ev.is_null() {
                let eid = (*ev).event_id;
                if eid == MPV_EVENT_FILE_LOADED {
                    loaded = true;
                } else if eid == MPV_EVENT_SHUTDOWN || eid == MPV_EVENT_END_FILE {
                    break;
                }
            }
            if loaded
                && update_flag.load(Ordering::Acquire)
                && get_time_pos(mpv).is_some()
                && (mpv_render_context_update(rctx) & MPV_RENDER_UPDATE_FRAME) != 0
            {
                break;
            }
        }
        if !loaded {
            return Err("Timed out waiting for mpv to load file".to_string());
        }

        Ok(Some(update_flag))
    }
}

unsafe fn run_offscreen_render_loop<W: std::io::Write, F: FnMut(f64)>(
    guard: &OffscreenEglGuard,
    update_flag: &AtomicBool,
    cfg: &MpvEncodeConfig<'_>,
    writer: &mut W,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String> {
    unsafe {
        let stride = (cfg.width as usize) * 4;
        let mut buf = vec![0u8; stride * (cfg.height as usize)];
        let dur = (cfg.end_secs - cfg.start_secs).max(0.1);

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string());
            }

            if let Some(tpos) = get_time_pos(guard.mpv) {
                if tpos > cfg.end_secs + 0.005 {
                    break;
                }
                on_progress(((tpos - cfg.start_secs) / dur).clamp(0.0, 1.0));
            }

            update_flag.store(false, Ordering::Release);
            mpv_render_context_update(guard.rctx);

            let mut fbo_param = MpvOpenGlFbo {
                fbo: guard.fbo as c_int,
                w: cfg.width,
                h: cfg.height,
                internal_format: GL_RGBA8,
            };
            let mut flip_y: c_int = 0;
            let mut render_params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                    data: (&mut fbo_param as *mut MpvOpenGlFbo) as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_FLIP_Y,
                    data: (&mut flip_y as *mut c_int) as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            if mpv_render_context_render(guard.rctx, render_params.as_mut_ptr()) < 0 {
                return Err("mpv offscreen render failed".to_string());
            }

            glBindFramebuffer(GL_FRAMEBUFFER, guard.fbo);
            glReadPixels(
                0,
                0,
                cfg.width,
                cfg.height,
                GL_BGRA,
                GL_UNSIGNED_BYTE,
                buf.as_mut_ptr() as *mut c_void,
            );

            writer
                .write_all(&buf)
                .map_err(|e| format!("Failed writing rendered frame to ffmpeg: {e}"))?;

            if !run_cmd(guard.mpv, &["frame-step"]) {
                break;
            }

            let step_deadline = Instant::now() + Duration::from_secs(3);
            let mut got_next = false;
            let mut eof = false;
            while Instant::now() < step_deadline {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("Cancelled".to_string());
                }
                if update_flag.load(Ordering::Acquire) {
                    got_next = true;
                    break;
                }
                let ev = mpv_wait_event(guard.mpv, 0.005);
                if !ev.is_null() {
                    let eid = (*ev).event_id;
                    if eid == MPV_EVENT_END_FILE || eid == MPV_EVENT_SHUTDOWN {
                        eof = true;
                        break;
                    }
                }
            }
            if eof || !got_next {
                break;
            }
        }

        on_progress(1.0);
        Ok(())
    }
}

/// Renders frames using the exact same libmpv OpenGL shader pipeline (`vo_gpu`) as the preview,
/// writing top-down BGRA frames directly to `writer`.
/// Returns `Ok(false)` if an offscreen EGL OpenGL context is unavailable on this host.
pub fn render_mpv_frames<W: std::io::Write, F: FnMut(f64)>(
    cfg: &MpvEncodeConfig<'_>,
    writer: &mut W,
    cancel_flag: &AtomicBool,
    on_progress: F,
) -> Result<bool, String> {
    unsafe {
        setlocale(LC_NUMERIC, c"C".as_ptr());

        let Some(mut guard) = init_offscreen_egl() else {
            return Ok(false);
        };
        if !create_offscreen_fbo(&mut guard, cfg.width, cfg.height) {
            return Ok(false);
        }
        let Some(update_flag) = setup_offscreen_mpv(&mut guard, cfg, cancel_flag)? else {
            return Ok(false);
        };
        run_offscreen_render_loop(&guard, &update_flag, cfg, writer, cancel_flag, on_progress)?;
        Ok(true)
    }
}
