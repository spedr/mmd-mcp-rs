//! Pictures and videos.

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{mem, ptr};

use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageFormat, RgbImage};
use mmd_protocol::{DialogAnswer, Run, Step};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, PW_RENDERFULLCONTENT};

use crate::files::{extension, output};
use crate::mmd::{Mmd, check_frame, editable, go_to};

const DEFAULT_WIDTH: u32 = 768;
const MAX_FRAMES: usize = 16;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Capture {
    /// Frames to show, at most 16; the current frame by default.
    #[serde(default)]
    frames: Vec<u32>,
    #[serde(default)]
    view: View,
    /// Also saves the picture at full size in this new file (.png, .bmp or .jpg). One
    /// frame only.
    path: Option<PathBuf>,
    /// Width in pixels to scale larger pictures down to, 768 by default.
    max_width: Option<u32>,
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum View {
    /// The scene through the project camera, at the output size.
    #[default]
    Render,
    /// The whole MMD window, with its panels and timeline.
    Window,
}

/// Returns each picture as PNG bytes.
pub(crate) fn capture(mmd: &mut Mmd, input: &Capture) -> Result<Vec<(u32, Vec<u8>)>> {
    ensure!(input.frames.len() <= MAX_FRAMES, "capture takes at most {MAX_FRAMES} frames");
    ensure!(input.path.is_none() || input.frames.len() < 2, "`path` works with one frame only");
    let path = input.path.as_ref().map(|path| output(path, false)).transpose()?;
    let scene = mmd.scene()?;
    let current = [scene.frame];
    let frames = if input.frames.is_empty() { &current[..] } else { &input.frames };
    let width = input.max_width.unwrap_or(DEFAULT_WIDTH).max(16);
    let moves = frames.iter().any(|&frame| frame != scene.frame);
    if moves {
        editable(&scene)?;
        frames.iter().try_for_each(|&frame| check_frame(frame))?;
    }
    if input.view == View::Render {
        // With a model selected, MMD ignores camera keys and draws no shadows. Going
        // back to a heavy model can take seconds, so leave the camera selected.
        mmd.steps(vec![Step::SelectModel(None)])?;
    }
    let shoot = |frame: u32| {
        let mut steps = if moves { vec![go_to(frame)] } else { Vec::new() };
        steps.push(Step::Frames(1));
        let picture = match input.view {
            View::Render => render(mmd, steps)?,
            View::Window => {
                mmd.steps(steps)?;
                window(scene.window as usize as HWND)?
            }
        };
        if let Some(path) = &path {
            picture.save(path).with_context(|| format!("cannot save {}", path.display()))?;
        }
        let picture =
            if picture.width() > width { picture.thumbnail(width, u32::MAX) } else { picture };
        let mut png = Cursor::new(Vec::new());
        picture.write_to(&mut png, ImageFormat::Png)?;
        Ok((frame, png.into_inner()))
    };
    let pictures = frames.iter().copied().map(shoot).collect();
    if moves {
        mmd.steps(vec![go_to(scene.frame), Step::Frames(1)])?;
    }
    pictures
}

fn render(mmd: &mut Mmd, mut steps: Vec<Step>) -> Result<DynamicImage> {
    let file = std::env::temp_dir().join("mmd-mcp").join(format!("{}.bmp", std::process::id()));
    // MMD writes the picture while it renders the next frame.
    steps.extend([Step::Command(276), Step::Frames(1)]);
    let files = vec![file.to_string_lossy().into_owned()];
    let outcome = mmd.run(Run { steps, files, ..Run::default() })?;
    let bytes = fs::read(&file).with_context(|| {
        format!("MMD did not write the picture: {}", outcome.messages.join(" / "))
    })?;
    fs::remove_file(&file)?;
    let picture = image::load_from_memory_with_format(&bytes, ImageFormat::Bmp)?;
    Ok(DynamicImage::ImageRgb8(picture.into_rgb8()))
}

fn window(window: HWND) -> Result<DynamicImage> {
    // SAFETY: a query that accepts any window.
    ensure!(unsafe { IsIconic(window) } == 0, "the MMD window is minimized; use the render view");
    let mut area = RECT::default();
    // SAFETY: `area` is writable; a stale window makes the call fail.
    let found = unsafe { GetWindowRect(window, &raw mut area) };
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    ensure!(found != 0 && width > 0 && height > 0, "the MMD window has no size");
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: every object is created here, used only while alive, and released.
    // `pixels` holds the `height` rows of 32-bit pixels the header asks for.
    let copied = unsafe {
        let screen = GetDC(ptr::null_mut());
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap);
        let printed = PrintWindow(window, memory, PW_RENDERFULLCONTENT);
        SelectObject(memory, previous);
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..info.bmiHeader
        };
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &raw mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(ptr::null_mut(), screen);
        printed != 0 && rows == height
    };
    ensure!(copied, "Windows could not copy the MMD window");
    let colors =
        pixels.as_chunks::<4>().0.iter().flat_map(|&[blue, green, red, _]| [red, green, blue]);
    let picture = RgbImage::from_raw(width as u32, height as u32, colors.collect());
    Ok(picture.context("the window picture is incomplete")?.into())
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportVideo {
    /// The .avi file to write.
    path: PathBuf,
    /// First frame, 0 by default.
    #[serde(default)]
    first: u32,
    /// Last frame, inclusive.
    last: u32,
    /// Frames per second of the video, 1 to 240; 30 by default, as in the timeline.
    fps: Option<f32>,
    /// Part of a codec name; "AVI Raw" (uncompressed) by default. An unknown name
    /// fails with the list of installed codecs.
    codec: Option<String>,
    /// Includes the project's audio.
    #[serde(default)]
    audio: bool,
    /// Replace an existing file.
    #[serde(default)]
    overwrite: bool,
    /// How long to wait for the export to end, 20 by default and at most 45. Other tools
    /// wait too.
    wait_seconds: Option<u64>,
}

pub(crate) fn export_video(mmd: &mut Mmd, input: &ExportVideo) -> Result<Value> {
    ensure!(input.first <= input.last, "`first` must not be after `last`");
    ensure!(extension(&input.path) == "avi", "MMD writes .avi videos only");
    let fps = input.fps.unwrap_or(30.0);
    ensure!((1.0..=240.0).contains(&fps), "fps goes from 1 to 240");
    let path = output(&input.path, input.overwrite)?;
    let mut dialog = vec![
        Step::Type(609, input.first.to_string()),
        Step::Type(610, input.last.to_string()),
        Step::Type(611, fps.to_string()),
        Step::ChooseText(628, input.codec.clone().unwrap_or_else(|| "AVI Raw".into())),
    ];
    let scene = mmd.scene()?;
    editable(&scene)?;
    check_frame(input.last)?;
    if input.audio {
        ensure!(!scene.audio.is_empty(), "the project has no audio");
        dialog.push(Step::Check(614, true));
    }
    dialog.push(Step::Command(1));
    let outcome = mmd.run(Run {
        steps: vec![Step::SelectModel(None), Step::Command(223), Step::Frames(1)],
        files: vec![path.to_string_lossy().into_owned()],
        cleanup: Vec::new(),
        dialogs: vec![DialogAnswer { templates: [608, 654], steps: dialog }],
        color: None,
    })?;
    let started = Instant::now();
    ensure!(input.wait_seconds.is_none_or(|wait| wait <= 45), "wait_seconds goes up to 45");
    let wait = Duration::from_secs(input.wait_seconds.unwrap_or(20));
    let mut scene = mmd.scene()?;
    ensure!(scene.recording, "MMD did not start the export: {}", outcome.messages.join(" / "));
    while scene.recording && started.elapsed() < wait {
        sleep(Duration::from_millis(100));
        scene = mmd.scene()?;
    }
    let size = fs::metadata(&path).map_or(0, |file| file.len());
    Ok(json!({ "path": path, "recording": scene.recording, "frame": scene.frame, "bytes": size }))
}
