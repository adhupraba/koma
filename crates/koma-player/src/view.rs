//! The picture of a film in a texture that a screen shows (ADR-0025).
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;

use std::mem::{self, Discriminant};
use std::time::Instant;

use koma_render::frame::{GpuFrame, RenderError};
use koma_render::{
    Encoding, FrameTiming, Output, Renderer, Scaler, SubtitleImage, SubtitleSlot, wgpu,
};

use crate::picture::{gpu_frame, source_frame, subtitle_image};
use crate::player::{Picture, Player};

/// What [`VideoView::draw`] came to.
#[derive(Debug, Default)]
pub struct Drawn {
    /// A texture that is not the one from before, to be shown from now on.
    pub texture: Option<wgpu::Texture>,
    /// Whether to draw again with the next frame of the screen.
    pub again: bool,
    /// What failed, given once for each kind of error and film.
    pub error: Option<RenderError>,
}

/// [`Renderer::draw_gpu`]. Tests put a fake here, because a fake surface must never reach a driver.
type DrawGpu = fn(
    &mut Renderer,
    &wgpu::Device,
    &wgpu::Queue,
    &GpuFrame<'_>,
    &wgpu::Texture,
    Output<'_>,
) -> Result<wgpu::SubmissionIndex, RenderError>;

/// The film that is drawn.
struct Film {
    sample_aspect: (u32, u32),
    /// The size that the player draws subtitles for.
    told: Option<(u32, u32)>,
    /// Whether a picture of this film has come, and not only ones of the film before.
    started: bool,
}

/// Draws the pictures of a [`Player`] into a texture, one film after another.
pub struct VideoView {
    device: wgpu::Device,
    queue: wgpu::Queue,
    ambient: f32,
    renderer: Option<Renderer>,
    draw_gpu: DrawGpu,
    texture: Option<wgpu::Texture>,
    film: Option<Film>,
    playing: bool,
    /// The renderer has lost the subtitles, so they are given again.
    lost_subtitles: bool,
    /// The last draw failed.
    retry: bool,
    /// The kinds of error given for this film.
    reported: Vec<Discriminant<RenderError>>,
}

impl VideoView {
    /// A view without a film that draws with `device`. `ambient` is the level of the glow, from 0 (off) to 1.
    #[must_use]
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, ambient: f32) -> Self {
        Self {
            device,
            queue,
            ambient,
            renderer: None,
            draw_gpu: Renderer::draw_gpu,
            texture: None,
            film: None,
            playing: false,
            lost_subtitles: false,
            retry: false,
            reported: Vec::new(),
        }
    }

    /// Takes a renderer that was made on the same device, so that this thread does not have to compile its pipelines.
    /// One that comes when there already is one is dropped.
    pub fn set_renderer(&mut self, renderer: Renderer) {
        self.renderer.get_or_insert(renderer);
    }

    /// Whether the film plays, which the player does not tell. While it does, every draw asks for another.
    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// Begins another film, whose pixels have this shape. Call it before the player gets the command that opens it:
    /// nothing is drawn until a picture of a new epoch comes, so the film before does not show again.
    pub fn film(&mut self, sample_aspect: (u32, u32)) {
        self.forget_film();
        self.reported.clear();
        self.film = Some(Film {
            sample_aspect,
            told: None,
            started: false,
        });
    }

    /// Draws the picture for the instant `at` when there is something new to see. `size` is the size of the screen
    /// that shows the film, in physical pixels; nothing happens while one side is zero, or without a film. Call it on
    /// the thread that submits to the queue.
    pub fn draw(&mut self, player: &mut Player, size: (u32, u32), at: Instant) -> Drawn {
        let Some(film) = self.film.as_mut() else {
            return Drawn::default();
        };
        if size.0 == 0 || size.1 == 0 {
            return Drawn::default();
        }
        if film.told != Some(size) {
            player.set_subtitle_output(size);
            film.told = Some(size);
        }
        let renderer = self
            .renderer
            .get_or_insert_with(|| Renderer::new(&self.device));
        let mut picture = player.frame_at(at);
        let again = self.playing || picture.busy;
        // Until a picture of another epoch comes, the player may still give one of the film before.
        film.started |= picture.discontinuity;
        if !film.started {
            return Drawn {
                again,
                ..Drawn::default()
            };
        }
        let sample_aspect = film.sample_aspect;
        let kept = self.texture.take();
        let kept = kept.filter(|texture| (texture.width(), texture.height()) == size);
        let is_new = kept.is_none();
        let texture = kept.unwrap_or_else(|| video_texture(&self.device, size));
        // The renderer keeps the subtitles, so they are given only when they change or when it has lost them.
        let subtitled = mem::take(&mut self.lost_subtitles) || picture.fresh_subtitles;
        let mut given = Ok(());
        if subtitled {
            let staged = picture.staged_subtitles.take();
            let image = picture.subtitles.map(subtitle_image);
            given = give_subtitles(renderer, &self.device, &self.queue, staged, image.as_ref());
        }
        let mut uploaded = Ok(());
        let mut drawn = Ok(());
        if picture.fresh || subtitled || is_new || self.retry || renderer.wants_redraw() {
            let output = output(self.ambient, &picture);
            let frame = picture.frame;
            if frame.is_some_and(|frame| gpu_frame(frame, sample_aspect).is_some()) {
                let draw = self.draw_gpu;
                let surface = player.draw_surface(sample_aspect, &self.queue, |surface| {
                    let done = draw(
                        renderer,
                        &self.device,
                        &self.queue,
                        surface,
                        &texture,
                        output,
                    );
                    done.map(drop)
                });
                drawn = surface.unwrap_or(Ok(()));
            } else {
                let mut encoder = self
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                if picture.fresh {
                    if let Some(slot) = picture.staged.take() {
                        renderer.upload_staged(&self.device, &self.queue, &mut encoder, slot);
                    } else if let Some(frame) = frame {
                        let source = source_frame(frame, sample_aspect);
                        uploaded = renderer.upload(&self.device, &self.queue, &source);
                    }
                }
                drawn = renderer.draw(&self.device, &mut encoder, &texture, output);
                self.queue.submit([encoder.finish()]);
            }
        }
        // A failed draw is tried again, and may have taken subtitles that still waited for it.
        self.retry = drawn.is_err();
        self.lost_subtitles = drawn.is_err() && !renderer.has_subtitles();
        let again = again || renderer.wants_redraw();
        let error = [given, uploaded, drawn]
            .into_iter()
            .filter_map(Result::err)
            .find(|&error| self.is_news(error));
        let shown = is_new.then(|| texture.clone());
        self.texture = Some(texture);
        Drawn {
            texture: shown,
            again,
            error,
        }
    }

    /// Lets go of the film: the imported surfaces, the subtitles and this view's hold on its texture. The texture
    /// itself is not touched, so a screen that still shows it keeps the last picture. Call it before the player
    /// stops, so that no imported surface outlives the decoder's frames (ADR-0066).
    pub fn forget_film(&mut self) {
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.forget_film();
        }
        self.film = None;
        self.texture = None;
        self.lost_subtitles = false;
        self.retry = false;
    }

    /// Lets go of the film and of the renderer, before the graphics device goes. A second call does nothing.
    pub fn end(&mut self) {
        self.forget_film();
        self.renderer = None;
    }

    /// Whether this kind of error has not been given for this film. The list is as long as there are kinds.
    fn is_news(&mut self, error: RenderError) -> bool {
        let kind = mem::discriminant(&error);
        let is_news = !self.reported.contains(&kind);
        if is_news {
            self.reported.push(kind);
        }
        is_news
    }
}

/// The texture the picture is drawn into, which a screen samples. It can be copied, so that tests can read it.
fn video_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("koma video picture"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            .union(wgpu::TextureUsages::TEXTURE_BINDING)
            .union(wgpu::TextureUsages::COPY_SRC),
        view_formats: &[],
    })
}

/// Gives the renderer the subtitles, from their upload buffer when there is one. A refused image takes the old one off.
fn give_subtitles(
    renderer: &mut Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    staged: Option<SubtitleSlot>,
    image: Option<&SubtitleImage<'_>>,
) -> Result<(), RenderError> {
    if let Some(slot) = staged {
        renderer.set_subtitles_staged(device, slot);
        return Ok(());
    }
    renderer
        .set_subtitles(device, queue, image)
        .inspect_err(|_| {
            // Taking the subtitles off cannot fail.
            let _ = renderer.set_subtitles(device, queue, None);
        })
}

/// How a picture of the player is drawn: ambient light at `ambient`, dynamic peak on and no glass.
fn output(ambient: f32, picture: &Picture<'_>) -> Output<'static> {
    Output {
        ambient,
        frame: FrameTiming {
            new: picture.fresh,
            discontinuity: picture.discontinuity,
            elapsed: picture.elapsed,
        },
        ..Output::new(Scaler::Bicubic, Encoding::Srgb8)
    }
}
