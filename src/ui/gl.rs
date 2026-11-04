use std::error::Error;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Instant;

use glow::HasContext;
use glutin::config::{Api, Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::prelude::{GlSurface, NotCurrentGlContext};
use glutin::surface::{Surface, WindowSurface};
use glutin_winit::{ApiPreference, DisplayBuilder, GlWindow};
use raw_window_handle::HasWindowHandle;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Fullscreen, Window, WindowAttributes, WindowId};

pub const WIDTH: u32 = 480;
pub const HEIGHT: u32 = 272;

pub trait App {
    fn update(&mut self, ui: &mut egui::Ui);
}

pub struct Options {
    pub fullscreen: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { fullscreen: true }
    }
}

struct Gl {
    window: Window,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    gl: Arc<glow::Context>,
    painter: egui_glow::Painter,
    input: egui_winit::State,
}

struct Runner<A, F> {
    options: Options,
    ctx: egui::Context,
    make: Option<F>,
    app: Option<A>,
    gl: Option<Gl>,
    error: Option<Box<dyn Error>>,
}

pub fn run<A, F>(options: Options, make: F) -> Result<(), Box<dyn Error>>
where
    A: App,
    F: FnOnce(egui::Context) -> A,
{
    let event_loop = EventLoop::<()>::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let ctx = egui::Context::default();
    let proxy: EventLoopProxy<()> = event_loop.create_proxy();
    ctx.set_request_repaint_callback(move |_| {
        let _ = proxy.send_event(());
    });
    let mut runner = Runner {
        options,
        ctx,
        make: Some(make),
        app: None,
        gl: None,
        error: None,
    };
    event_loop.run_app(&mut runner)?;
    match runner.error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn pick(configs: Box<dyn Iterator<Item = Config> + '_>) -> Config {
    configs
        .min_by_key(|c| (c.num_samples(), c.depth_size(), c.stencil_size()))
        .expect("no GL config")
}

impl<A, F> Runner<A, F>
where
    A: App,
    F: FnOnce(egui::Context) -> A,
{
    fn create(&mut self, event_loop: &ActiveEventLoop) -> Result<Gl, Box<dyn Error>> {
        let mut attributes = WindowAttributes::default()
            .with_title("ttycnc")
            .with_inner_size(PhysicalSize::new(WIDTH, HEIGHT))
            .with_decorations(!self.options.fullscreen);
        if self.options.fullscreen {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let template = ConfigTemplateBuilder::new().with_api(Api::GLES2);
        let (window, config) = DisplayBuilder::new()
            .with_preference(ApiPreference::PreferEgl)
            .with_window_attributes(Some(attributes))
            .build(event_loop, template, pick)?;
        let window = window.ok_or("no window")?;
        let display = config.display();
        let context = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(Some(Version::new(2, 0))))
            .build(Some(window.window_handle()?.as_raw()));
        let context = unsafe { display.create_context(&config, &context)? };
        let surface = window.build_surface_attributes(Default::default())?;
        let surface = unsafe { display.create_window_surface(&config, &surface)? };
        let context = context.make_current(&surface)?;
        let gl = Arc::new(unsafe {
            glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s))
        });
        unsafe {
            log::info!(
                "GL {} / GLSL {} / {}",
                gl.get_parameter_string(glow::VERSION),
                gl.get_parameter_string(glow::SHADING_LANGUAGE_VERSION),
                gl.get_parameter_string(glow::RENDERER),
            );
        }
        let painter =
            egui_glow::Painter::new(gl.clone(), "", Some(egui_glow::ShaderVersion::Es100), false)?;
        let input = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(painter.max_texture_side()),
        );
        Ok(Gl {
            window,
            surface,
            context,
            gl,
            painter,
            input,
        })
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(gl), Some(app)) = (self.gl.as_mut(), self.app.as_mut()) else {
            return;
        };
        let started = Instant::now();
        let raw = gl.input.take_egui_input(&gl.window);
        let mut output = self.ctx.run_ui(raw, |ui| app.update(ui));
        gl.input
            .handle_platform_output(&gl.window, output.platform_output);
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let size = gl.window.inner_size();
        unsafe {
            gl.gl.viewport(0, 0, size.width as i32, size.height as i32);
            gl.gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        gl.painter.paint_and_update_textures(
            [size.width, size.height],
            output.pixels_per_point,
            &primitives,
            &mut output.textures_delta,
        );
        if let Err(err) = gl.surface.swap_buffers(&gl.context) {
            log::error!("swap buffers: {err}");
        }
        log::trace!("frame in {:?}", started.elapsed());
        let delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay);
        match delay {
            Some(d) if d.is_zero() => gl.window.request_redraw(),
            Some(d) => {
                if let Some(at) = Instant::now().checked_add(d) {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(at));
                }
            }
            None => {}
        }
    }
}

impl<A, F> ApplicationHandler for Runner<A, F>
where
    A: App,
    F: FnOnce(egui::Context) -> A,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gl.is_some() {
            return;
        }
        match self.create(event_loop) {
            Ok(gl) => {
                gl.window.request_redraw();
                self.gl = Some(gl);
                if let Some(make) = self.make.take() {
                    self.app = Some(make(self.ctx.clone()));
                }
            }
            Err(err) => {
                self.error = Some(err);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        if let Some(gl) = &self.gl {
            gl.window.request_redraw();
        }
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if let (winit::event::StartCause::ResumeTimeReached { .. }, Some(gl)) = (cause, &self.gl) {
            gl.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                event_loop.set_control_flow(ControlFlow::Wait);
                self.redraw(event_loop);
                return;
            }
            WindowEvent::Resized(size) => {
                if let (Some(gl), Some(w), Some(h)) = (
                    &self.gl,
                    NonZeroU32::new(size.width),
                    NonZeroU32::new(size.height),
                ) {
                    gl.surface.resize(&gl.context, w, h);
                }
            }
            _ => {}
        }
        if let Some(gl) = self.gl.as_mut() {
            let response = gl.input.on_window_event(&gl.window, &event);
            if response.repaint {
                gl.window.request_redraw();
            }
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(mut gl) = self.gl.take() {
            gl.painter.destroy();
        }
    }
}
