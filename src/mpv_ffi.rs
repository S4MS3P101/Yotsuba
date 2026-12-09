use std::os::raw::{c_char, c_double, c_int, c_uint, c_void};

#[repr(C)]
pub(crate) struct MpvHandle {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct MpvRenderContext {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct MpvRenderParam {
    pub(crate) param_type: c_int,
    pub(crate) data: *mut c_void,
}

#[repr(C)]
pub(crate) struct MpvOpenGlInitParams {
    pub(crate) get_proc_address:
        Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>,
    pub(crate) get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub(crate) struct MpvOpenGlFbo {
    pub(crate) fbo: c_int,
    pub(crate) w: c_int,
    pub(crate) h: c_int,
    pub(crate) internal_format: c_int,
}

#[repr(C)]
pub(crate) struct MpvEvent {
    pub(crate) event_id: c_int,
    pub(crate) error: c_int,
    pub(crate) reply_userdata: u64,
    pub(crate) data: *mut c_void,
}

pub(crate) const LC_NUMERIC: c_int = 1;

pub(crate) const MPV_EVENT_NONE: c_int = 0;
pub(crate) const MPV_EVENT_SHUTDOWN: c_int = 1;
pub(crate) const MPV_EVENT_COMMAND_REPLY: c_int = 5;
pub(crate) const MPV_EVENT_END_FILE: c_int = 7;
pub(crate) const MPV_EVENT_FILE_LOADED: c_int = 8;

pub(crate) const SEEK_REPLY_ID: u64 = 42;

pub(crate) const MPV_FORMAT_DOUBLE: c_int = 5;

pub(crate) const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub(crate) const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub(crate) const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub(crate) const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub(crate) const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;

pub(crate) const GL_FRAMEBUFFER_BINDING: c_uint = 0x8CA6;
pub(crate) const GL_FRAMEBUFFER: c_uint = 0x8D40;
pub(crate) const GL_RENDERBUFFER: c_uint = 0x8D41;
pub(crate) const GL_COLOR_ATTACHMENT0: c_uint = 0x8CE0;
pub(crate) const GL_RGBA8: c_int = 0x8058;
pub(crate) const GL_BGRA: c_uint = 0x80E1;
pub(crate) const GL_UNSIGNED_BYTE: c_uint = 0x1401;

pub(crate) const EGL_ALPHA_SIZE: c_int = 0x3021;
pub(crate) const EGL_BLUE_SIZE: c_int = 0x3022;
pub(crate) const EGL_GREEN_SIZE: c_int = 0x3023;
pub(crate) const EGL_HEIGHT: c_int = 0x3056;
pub(crate) const EGL_NONE: c_int = 0x3038;
pub(crate) const EGL_PBUFFER_BIT: c_int = 0x0001;
pub(crate) const EGL_RED_SIZE: c_int = 0x3024;
pub(crate) const EGL_SURFACE_TYPE: c_int = 0x3033;
pub(crate) const EGL_WIDTH: c_int = 0x3057;
pub(crate) const EGL_RENDERABLE_TYPE: c_int = 0x3040;
pub(crate) const EGL_OPENGL_API: c_uint = 0x30A2;
pub(crate) const EGL_OPENGL_BIT: c_int = 0x0008;

unsafe extern "C" {
    pub(crate) fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
    pub(crate) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

#[link(name = "EGL")]
unsafe extern "C" {
    pub(crate) fn eglGetProcAddress(procname: *const c_char) -> *mut c_void;
    pub(crate) fn eglGetDisplay(display_id: *mut c_void) -> *mut c_void;
    pub(crate) fn eglInitialize(dpy: *mut c_void, major: *mut c_int, minor: *mut c_int) -> c_uint;
    pub(crate) fn eglBindAPI(api: c_uint) -> c_uint;
    pub(crate) fn eglChooseConfig(
        dpy: *mut c_void,
        attrib_list: *const c_int,
        configs: *mut *mut c_void,
        config_size: c_int,
        num_config: *mut c_int,
    ) -> c_uint;
    pub(crate) fn eglCreatePbufferSurface(
        dpy: *mut c_void,
        config: *mut c_void,
        attrib_list: *const c_int,
    ) -> *mut c_void;
    pub(crate) fn eglCreateContext(
        dpy: *mut c_void,
        config: *mut c_void,
        share_context: *mut c_void,
        attrib_list: *const c_int,
    ) -> *mut c_void;
    pub(crate) fn eglMakeCurrent(
        dpy: *mut c_void,
        draw: *mut c_void,
        read: *mut c_void,
        ctx: *mut c_void,
    ) -> c_uint;
    pub(crate) fn eglDestroyContext(dpy: *mut c_void, ctx: *mut c_void) -> c_uint;
    pub(crate) fn eglDestroySurface(dpy: *mut c_void, surface: *mut c_void) -> c_uint;
    pub(crate) fn eglTerminate(dpy: *mut c_void) -> c_uint;
}

#[link(name = "GL")]
unsafe extern "C" {
    pub(crate) fn glGetIntegerv(pname: c_uint, data: *mut c_int);
    pub(crate) fn glGenFramebuffers(n: c_int, framebuffers: *mut c_uint);
    pub(crate) fn glBindFramebuffer(target: c_uint, framebuffer: c_uint);
    pub(crate) fn glDeleteFramebuffers(n: c_int, framebuffers: *const c_uint);
    pub(crate) fn glGenRenderbuffers(n: c_int, renderbuffers: *mut c_uint);
    pub(crate) fn glBindRenderbuffer(target: c_uint, renderbuffer: c_uint);
    pub(crate) fn glRenderbufferStorage(
        target: c_uint,
        internalformat: c_uint,
        width: c_int,
        height: c_int,
    );
    pub(crate) fn glFramebufferRenderbuffer(
        target: c_uint,
        attachment: c_uint,
        renderbuffertarget: c_uint,
        renderbuffer: c_uint,
    );
    pub(crate) fn glDeleteRenderbuffers(n: c_int, renderbuffers: *const c_uint);
    pub(crate) fn glReadPixels(
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
        format: c_uint,
        type_: c_uint,
        pixels: *mut c_void,
    );
}

#[link(name = "mpv")]
unsafe extern "C" {
    pub(crate) fn mpv_create() -> *mut MpvHandle;
    pub(crate) fn mpv_initialize(ctx: *mut MpvHandle) -> c_int;
    pub(crate) fn mpv_terminate_destroy(ctx: *mut MpvHandle);
    pub(crate) fn mpv_set_option_string(
        ctx: *mut MpvHandle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int;
    pub(crate) fn mpv_set_property_string(
        ctx: *mut MpvHandle,
        name: *const c_char,
        data: *const c_char,
    ) -> c_int;
    pub(crate) fn mpv_get_property(
        ctx: *mut MpvHandle,
        name: *const c_char,
        format: c_int,
        data: *mut c_void,
    ) -> c_int;
    pub(crate) fn mpv_command(ctx: *mut MpvHandle, args: *mut *const c_char) -> c_int;
    pub(crate) fn mpv_command_async(
        ctx: *mut MpvHandle,
        reply_userdata: u64,
        args: *mut *const c_char,
    ) -> c_int;
    pub(crate) fn mpv_wait_event(ctx: *mut MpvHandle, timeout: c_double) -> *mut MpvEvent;

    pub(crate) fn mpv_render_context_create(
        res: *mut *mut MpvRenderContext,
        mpv: *mut MpvHandle,
        params: *mut MpvRenderParam,
    ) -> c_int;
    pub(crate) fn mpv_render_context_set_update_callback(
        ctx: *mut MpvRenderContext,
        callback: Option<unsafe extern "C" fn(*mut c_void)>,
        callback_ctx: *mut c_void,
    );
    pub(crate) fn mpv_render_context_update(ctx: *mut MpvRenderContext) -> u64;
    pub(crate) fn mpv_render_context_render(
        ctx: *mut MpvRenderContext,
        params: *mut MpvRenderParam,
    ) -> c_int;
    pub(crate) fn mpv_render_context_free(ctx: *mut MpvRenderContext);
}
