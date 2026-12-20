# cascii - Interactive ASCII Frame Generator

`cascii` is a high-performance, interactive tool for converting videos and image sequences into ASCII art frames.

**New:** `cascii` can now be used as both a CLI tool and a Rust library!

When converting a video, the output files will be placed in a directory named after the video file. For example, `cascii my_video.mp4` will create a `my_video` directory.

I recommend installing [cascii-viewer](https://github.com/cascii/cascii-viewer) to easily play any ascii animation generated or [decorator](https://github.com/cascii/decorator)

## Features

- **Interactive Mode**: If you don't provide arguments, `cascii` will prompt you for them.
- **Flexible Input**: Works with video files or directories of PNGs.
- **Performance**: Uses `ffmpeg` for fast frame extraction and parallel processing with Rayon for ASCII conversion.
- **Video Segments**: Specify start and end times to convert only a portion of a video.
- **Presets**: `--small` and `--large` flags for quick quality adjustments.
- **Non-interactive Mode**: Use `--default` to run without prompts, using default values.
- **Library Support**: Use cascii as a dependency in your own Rust projects.
- **Flexible FFmpeg**: Uses system ffmpeg by default, or accepts custom paths for bundled/embedded ffmpeg binaries.

## Requirements

- **FFmpeg**: Required for video conversion. cascii uses `ffmpeg` for frame extraction and `ffprobe` for video metadata.
  - By default, cascii looks for `ffmpeg` and `ffprobe` on your system PATH
  - For library usage, you can specify custom paths (useful for bundling ffmpeg with your application)

## Installation

### As a CLI Tool

An `install.sh` script is provided to build and install `cascii` to `/usr/local/bin`.

```bash
# Make sure you are in the cascii directory
./install.sh
```

You will be prompted for your password as it uses `sudo` to copy the binary.

Alternatively, install from crates.io (once published):

```bash
cargo install cascii
```

### As a Library

Add to your `Cargo.toml`:

```toml
[dependencies]
cascii = "0.35"
```

### In the browser (wasm)

Disabling the default `cli` feature drops the filesystem/ffmpeg pipeline and its CLI dependencies (`clap`, `dialoguer`, `indicatif`, `rayon`, `walkdir`, `dirs`, `ab_glyph`), leaving a core that compiles for `wasm32-unknown-unknown`:

```toml
[dependencies]
cascii = { version = "0.35", default-features = false }
```

The core exposes the in-memory single-image API in the `frame` module — no filesystem, no subprocesses, no threads:

```rust
use cascii::{image_bytes_to_frame, ConversionOptions};

let frame = image_bytes_to_frame(&png_or_jpeg_bytes, &ConversionOptions::default().with_columns(200))?;
let text = &frame.text;              // ASCII art, rows separated by '\n'
let cframe = frame.cframe_bytes();   // .cframe binary (char + RGB per cell)
```

Only `CellColorMode::ForegroundOnly` is supported in memory; the background-fitting modes stay in the filesystem pipeline.

## CLI Usage

### cascii

#### Interactive

Run `cascii` without any arguments to be guided through the process:

```bash
cascii
```

It will first ask you to select an input file from the current directory, then prompt for the output directory, and finally for the quality settings.

#### With Arguments

You can also provide arguments directly:

```bash
# Basic usage with a video file
cascii my_video.mp4 --out ./my_frames

# Using presets
cascii my_video.mp4 --out ./my_frames --large

# Non-interactive mode (will fail if input is not provided)
cascii my_video.mp4 --out ./my_frames --default

# Convert a 5-second clip starting at 10 seconds into the video
cascii my_video.mp4 --start 00:00:10 --end 00:00:15
```

#### Options

- `[input]`: (Optional) The input video file or directory of images.
- `-o`, `--out`: (Optional) The output directory. Defaults to the current directory.
- `--columns`: (Optional) The width of the output ASCII art.
- `--fps`: (Optional) The frames per second to extract from a video.
- `--font-ratio`: (Optional) The aspect ratio of the font used for rendering.
- `--start`: (Optional) The start time for video conversion (e.g., `00:01:23.456` or `83.456`).
- `--end`: (Optional) The end time for video conversion.
- `--preprocess`: (Optional) ffmpeg `-vf` filtergraph applied before ASCII conversion (video and single-image inputs).
- `--preprocess-preset`: (Optional) Built-in preprocessing preset (use `--list-preprocess-presets`).
- `--preprocess-output`: Run preprocessing as a standalone step, write the processed image/video here, and exit. For single-file inputs this can be a file path or a directory. For directories of images it must be a directory.
- `--list-preprocess-presets`: List built-in preprocessing presets and exit.
- `--default`: Skips all prompts and uses default values for any missing arguments.
- `-s`, `--small`: Uses smaller default values for quality settings.
- `-l`, `--large`: Uses larger default values for quality settings.
- `--colors`: Generate both `.txt` and `.cframe` (color) output files.
- `--color-only`: Generate only `.cframe` files (no `.txt`).
- `--fit-cell-backgrounds`: Use the original exhaustive foreground/background fitter.
- `--fit-cell-backgrounds-optimized`: Use the competing optimized foreground/background fitter. This conflicts with `--fit-cell-backgrounds`.
- `--audio`: Extract audio from the video to `audio.mp3`.
- `--luminance`: Luminance threshold (0-255) for what is considered transparent.
- `--keep-images`: Keep intermediate PNG frames after conversion.
- `--to-video`: Render ASCII frames into a video file (`.mp4`) instead of frame files. See [Export Movie](#export-movie).
- `--video-font-size`: Font size in pixels for `--to-video` rendering (default: `14`).
- `--crf`: CRF quality for `--to-video` encoding (0-51, lower = better, default: `18`).
- `--trim`: Trim equally from all sides of existing frames. Directional overrides: `--trim-left`, `--trim-right`, `--trim-top`, `--trim-bottom`.
- `--find-loop`: Detect repeated frame loops in a directory of `frame_*.txt` files.
- `-h`, `--help`: Shows the help message.
- `-V`, `--version`: Shows the version information.

## Compare Background Fitters

Build the release binary before benchmarking:

```bash
cargo build --release
```

Compare both implementations on the same image with one command:

```bash
scripts/compare_background_image.sh LNG.PNG
```

The script runs and times both fitters, verifies that their `.cframe` files are
byte-identical, and writes `legacy.png`, `optimized.png`, `side-by-side.png`,
`difference.png`, and `comparison.txt` to a timestamped directory under
`/tmp`. It exits with an error if the generated cframes differ.

An explicit output directory and column count can also be provided:

```bash
scripts/compare_background_image.sh LNG.PNG /tmp/cascii-lng-comparison 170
```

For a video, run the comparison script. It times both modes, renders both
outputs, and creates a side-by-side MP4:

```bash
scripts/compare_background_modes.sh input.mp4 /tmp/cascii-background-comparison 170 30 0 5
```

Arguments after the input are optional and represent output directory,
columns, FPS, start time, and end time.

## Experimental Metal background fitting (macOS)

Build the optional Metal backend and select it explicitly:

```bash
cargo build --release --features metal
target/release/cascii input.mp4 --out output --default --color-only --columns 160 --fit-cell-backgrounds-metal
```

The GPU kernel uses 32-bit floats. To preserve sensitive glyph/color choices, it
marks nearly tied scores and rounding boundaries for correction by the original
CPU fitter. Uniform-color results are cached across frames. Atlas preparation and
CPU corrections still use the original double-precision arithmetic; there are no
double-precision operations in the Metal shader. This remains experimental:
the correction threshold is a heuristic, not a guarantee of byte-identical output
for every possible input. Existing CPU modes are unchanged.

`--fast`, `--fidelity`, and `--bg-luminance` also work with this mode. Small grids,
short character ramps, and mostly invisible frames can be faster on the CPU.
The GPU pipeline and shared input/output buffers are reused, and only one GPU
submission is active at a time. Selecting Metal without macOS, a usable Metal
device, or the build feature returns an error instead of silently changing modes.

Generate comparison samples from an animation (at least six seconds long), plus
a generated colorful test animation:

```bash
python3 scripts/compare_metal_animation.py resources/demo_01.gif --out target/metal-comparison
```

The script requires FFmpeg and creates a **new** output directory. It compares
15 configurations covering columns, both analysis qualities, character ramps,
font ratio, and independent foreground/background thresholds. It saves original
and Metal `.cframe` files, lossless PNGs, timing/equality metrics in `summary.json`
and `comparison.json`, and selected MP4 comparisons. Video panels are CPU, Metal,
and an 8× amplified difference image, from left to right. Timings include resizing,
GPU transfer/synchronization, and CPU correction, but exclude image decoding,
file writes, rendering, and video encoding. Pipeline setup is reported separately.

# Export Movie

`cascii` can render ASCII art frames into an MP4 video file using `--to-video`. This works both from a source video (full pipeline) and from a directory of previously generated frames.

## From a Video File

Convert a video to an ASCII video in one command:

```bash
# White on black (default)
cascii input.mp4 --to-video --default

# Color — each character rendered in its original pixel color
cascii input.mp4 --to-video --colors --default

# Color with audio
cascii input.mp4 --to-video --colors --audio --default
```

## From Existing Frames

If you already have a directory of `.cframe` or `.txt` files from a previous `cascii` run, you can render them to video directly:

```bash
# From .cframe files (color) — auto-detected if present
cascii ./my_frames/ --to-video --fps 30 --default

# From .txt files (white on black) — used if no .cframe files exist
cascii ./my_frames/ --to-video --fps 24 --default

# With audio (uses audio.mp3 from the directory if present)
cascii ./my_frames/ --to-video --fps 30 --audio --default
```

When rendering from a directory, `cascii` scans for `.cframe` files first (full color). If none are found, it falls back to `.txt` files (white on black).

## Options

| Flag | Description | Default |
|------|-------------|---------|
| `--to-video` | Enable video output mode | off |
| `--colors` / `--color-only` | Generate color data (needed for color video from a source video) | off (white on black) |
| `--video-font-size <PX>` | Font size in pixels — controls output video resolution | `14` |
| `--crf <0-51>` | H.264 quality (lower = better quality, larger file) | `18` (visually lossless) |
| `--audio` | Mux audio into the output video | off |
| `--columns <N>` | ASCII width in characters | `400` |
| `--fps <N>` | Frames per second | `30` |

**Output resolution** is determined by `columns × font_size`. For example:

| Columns | Font Size | Approximate Width |
|---------|-----------|-------------------|
| 120 | 10 | ~960px |
| 200 | 14 | ~2800px |
| 200 | 32 | ~6400px |
| 400 | 14 | ~5600px |

## Examples

```bash
# Small compact video
cascii input.mp4 --to-video --colors --default --columns 120 --video-font-size 10

# Medium, readable characters
cascii input.mp4 --to-video --colors --default --columns 200 --video-font-size 14

# Large characters, high resolution
cascii input.mp4 --to-video --colors --default --columns 200 --video-font-size 32

# Lower quality, smaller file size
cascii input.mp4 --to-video --colors --default --crf 28

# Custom output path
cascii input.mp4 --to-video --colors --default -o my_ascii_video.mp4

# Standalone preprocessing: remove a white background from a single image
cascii portrait.png --preprocess-preset bg-white --preprocess-output ./preprocessed

# Standalone preprocessing: write a keyed video and exit
cascii input.mp4 --preprocess-preset bg-black --preprocess-output ./preprocessed.mp4 --default

# Contour-style preprocessing (raw ffmpeg filtergraph)
cascii input.mp4 --default --preprocess "format=gray,edgedetect=mode=colormix:high=0.2:low=0.05,eq=contrast=2.5:brightness=-0.1"

# Built-in preprocessing preset
cascii input.mp4 --default --preprocess-preset contours

# Specific time range with audio
cascii input.mp4 --to-video --colors --audio --default --start 00:00:10 --end 00:00:20

# Render existing frames to video
cascii ./my_frames/ --to-video --fps 30 --default --video-font-size 12
```

### Examples:

#### Source image:

![Source image](resources/source.png)

#### Test 1:

settings:

````
Luminance: 1
Font Ratio: 0.7
Columns: 400
````
![Test 1 output](resources/test_01.png)

#### Test 2:

settings:

````
Luminance: 35
Font Ratio: 0.7
Columns: 400
````
![Test 2 output](resources/test_02.png)

#### Test 3:

settings:

````
Luminance: 35
Font Ratio: 0.5
Columns: 400
````

![Test 3 output](resources/test_03.png)

#### Test 4:

settings:


````
Luminance: 35
Font Ratio: 1
Columns: 400
````
![Test 4 output](resources/test_04.png)

#### Test animation 1:

Reconstituting a few seconds from the clip [Aleph 2 by Max Cooper](https://www.youtube.com/watch?v=tNYfqklRehM) (around 2:30 to 3:00)

```
Frames: 960
Luminance: 30
Font Ratio: 0.7
Columns: 400
FPS: 30
```

![Demo](resources/demo_01.gif)

## Library Usage

`cascii` can be used as a Rust library in your own projects.

### Basic Example - Convert an Image to ASCII

```rust
use cascii::{AsciiConverter, ConversionOptions};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Create a converter with default configuration
    let converter = AsciiConverter::new();

    // Configure conversion options
    let options = ConversionOptions::default()
        .with_columns(200)
        .with_font_ratio(0.7)
        .with_luminance(20);

    // Convert image to ASCII file
    converter.convert_image(
        Path::new("input.png"),
        Path::new("output.txt"),
        &options
    )?;

    Ok(())
}
```

### Convert Image to String (No File)

```rust
use cascii::{AsciiConverter, ConversionOptions};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let converter = AsciiConverter::new();
    let options = ConversionOptions::default().with_columns(100);
    
    // Get ASCII as a string without writing to file
    let ascii_string = converter.image_to_string(
        Path::new("input.png"),
        &options
    )?;
    
    println!("{}", ascii_string);
    Ok(())
}
```

### Convert a Video to ASCII Frames

```rust
use cascii::{AsciiConverter, VideoOptions, ConversionOptions};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let converter = AsciiConverter::new();

    // Video extraction options
    let video_opts = VideoOptions {
        fps: 30,
        start: Some("0".to_string()),
        end: Some("10".to_string()),  // First 10 seconds
        columns: 400,
        extract_audio: false,
        preprocess_filter: None,
    };

    // ASCII conversion options
    let conv_opts = ConversionOptions::default()
        .with_font_ratio(0.7)
        .with_luminance(20);

    // Convert video
    converter.convert_video(
        Path::new("video.mp4"),
        Path::new("output_frames/"),
        &video_opts,
        &conv_opts,
        false  // Don't keep intermediate PNG files
    )?;

    Ok(())
}
```

### Using Presets

```rust
use cascii::AsciiConverter;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let converter = AsciiConverter::new();

    // Use built-in presets: "default", "small", or "large"
    let small_options = converter.options_from_preset("small")?;

    converter.convert_image(
        Path::new("input.png"),
        Path::new("output.txt"),
        &small_options
    )?;

    Ok(())
}
```

### Custom FFmpeg Path

By default, cascii uses `ffmpeg` and `ffprobe` from your system PATH. If you need to use bundled binaries or a custom installation, use `FfmpegConfig`:

```rust
use cascii::{AsciiConverter, FfmpegConfig, VideoOptions, ConversionOptions};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Configure custom ffmpeg paths
    let ffmpeg_config = FfmpegConfig::new()
        .with_ffmpeg("/path/to/ffmpeg")
        .with_ffprobe("/path/to/ffprobe");

    // Create converter with custom ffmpeg paths
    let converter = AsciiConverter::new()
        .with_ffmpeg_config(ffmpeg_config);

    let video_opts = VideoOptions {
        fps: 30,
        start: None,
        end: None,
        columns: 400,
        extract_audio: false,
        preprocess_filter: None,
    };

    let conv_opts = ConversionOptions::default();

    // Video conversion will use the specified ffmpeg binaries
    converter.convert_video(
        Path::new("video.mp4"),
        Path::new("output_frames/"),
        &video_opts,
        &conv_opts,
        false
    )?;

    Ok(())
}
```

This is useful for:
- **Desktop applications**: Bundle ffmpeg with your app for users who don't have it installed
- **Tauri/Electron apps**: Use sidecar binaries
- **Docker containers**: Use ffmpeg installed in a non-standard location
- **Testing**: Use a specific ffmpeg version

### API Reference

#### `AsciiConverter`

Main converter struct for ASCII art generation.

**Methods:**
- `new()` - Create converter with default configuration
- `with_config(config: AppConfig)` - Create with custom configuration
- `with_ffmpeg_config(config: FfmpegConfig)` - Set custom ffmpeg/ffprobe paths
- `from_config_file(path: &Path)` - Load configuration from file
- `convert_image(input, output, options)` - Convert image to ASCII file
- `image_to_string(input, options)` - Convert image to ASCII string
- `convert_video(input, output_dir, video_opts, conv_opts, keep_images)` - Convert video to ASCII frames
- `convert_video_to_video(input, video_opts, conv_opts, to_video_opts, callback)` - Convert video to ASCII video file (.mp4)
- `render_frames_to_video(input_dir, fps, to_video_opts, callback)` - Render existing .cframe/.txt frames to video file
- `convert_directory(input_dir, output_dir, options, keep_images)` - Convert directory of images
- `get_preset(name)` - Get a preset by name
- `options_from_preset(name)` - Get conversion options from a preset

#### `FfmpegConfig`

Configuration for ffmpeg/ffprobe binary paths.

**Methods:**
- `new()` - Create with default settings (uses system PATH)
- `with_ffmpeg(path)` - Set custom ffmpeg binary path
- `with_ffprobe(path)` - Set custom ffprobe binary path

#### `ConversionOptions`

Options for ASCII conversion.

**Fields:**
- `columns: Option<u32>` - Target width in characters
- `font_ratio: f32` - Font aspect ratio (width/height)
- `luminance: u8` - Luminance threshold (0-255)
- `ascii_chars: String` - ASCII character set (darkest to lightest)

**Methods:**
- `default()` - Create with default options
- `with_columns(columns)` - Set target width
- `with_font_ratio(ratio)` - Set font ratio
- `with_luminance(threshold)` - Set luminance threshold
- `with_ascii_chars(chars)` - Set custom character set

#### `VideoOptions`

Options for video conversion.

**Fields:**
- `fps: u32` - Frames per second to extract
- `start: Option<String>` - Start time (e.g., "00:01:23" or "83")
- `end: Option<String>` - End time
- `columns: u32` - Target width in characters
- `extract_audio: bool` - Whether to extract audio track from video

#### `ToVideoOptions`

Options for rendering ASCII frames to a video file.

**Fields:**
- `output_path: PathBuf` - Output video file path (e.g., "output.mp4")
- `font_size: f32` - Font size in pixels for rendering (default: 14.0)
- `crf: u8` - H.264 quality, 0-51 (default: 18, visually lossless)
- `mux_audio: bool` - Whether to mux audio into the output video

### Examples

See the `examples/` directory for complete examples:
- `simple_image.rs` - Basic image conversion
- `simple_video.rs` - Video conversion

Run examples with:
```bash
cargo run --example simple_image
cargo run --example simple_video
```

# Sample commands

## Test Image

./target/release/ascii-gen \
  --input ./some_frames_dir \
  --out ../output/sunset_hl \
  --font-ratio 0.7

## Test Video

./target/release/ascii-gen \
  --input ../input.webm \
  --out ../output/sunset_hl \
  --columns 800 \
  --fps 30 \
  --font-ratio 0.7

# Acknowledgements

This project is inspired by [developedbyed's video](https://www.youtube.com/watch?v=dUV8pobjZII) that I recommend watching, I reused the logic from his bash script and rewrote it in rust so that it could process faster files with more details. 

## Multiple frame sizes

Generate synchronized column-count variants from one image, image directory or video:

~~~sh
cascii input.mp4 --columns 55,58,61,67,73,80 --colors --out ./output --default
cascii input.mp4 --columns 55-73 --colors --out ./output --default
~~~

Ranges include every integer between the endpoints. Multi-size output defaults to
legacy frame directories plus an indexed binary asset, sharing one timeline and
one optional audio track. Use --size-format directory,json,binary,csv or
--size-format all to select exports. Specifying a format also enables asset
output for a single width. Existing scalar commands retain their normal layout.

See [MULTISIZE.md](MULTISIZE.md) for the Rust and WASM APIs, format specification,
resource limits, output paths, playback integration and test commands.

### Per-frame size selections (schema 2)

Multi-size manifests may carry `column_map`, one generated column count per logical frame. Version 2 requires this map; version 1 has no map and continues to use `default_columns`. The CSMV header version must match the manifest schema. All width variants remain in the asset, including those not selected by any frame. JSON and CSV-sidecar manifests use the same map.

Playback follows the saved map by default, including after seeks. A manual size selection overrides the map until `follow_column_map()` (Rust) / `followColumnMap()` (JS) is called. `set_column_map()` / `setColumnMap()` applies a validated live map without changing the animation clock or playback state. Maps must match the frame count and contain only generated widths.

### Loop discovery and repair engine

`cascii::loop_smoothing` exposes loop discovery, seam analysis, portable repair plans, frame maps, and foreground-signal reconstruction. Callers provide decoded RGB frames plus cancellation/progress callbacks; the engine has no Tauri, licensing, project database, or GUI dependency. Pure analysis and planning work with `default-features = false`, including on WebAssembly.

With the native `cli` feature, `interpolate_motion_bridge` uses FFmpeg to interpolate the middle pair of six context images. It returns numbered PNGs without either endpoint; callers control the workspace lifetime and can convert them at every requested ASCII width using the existing conversion APIs. This is a library API; a new interactive CLI command is not required to use it.

```rust,no_run
use cascii::loop_smoothing::{find_loop_suggestions, LoopControl};
use std::path::PathBuf;

# fn main() -> anyhow::Result<()> {
let paths: Vec<PathBuf> = vec![]; // decoded source-image paths, in playback order
let cancelled = || false;
let progress = |percent: f32, message: &str| eprintln!("{percent:.0}% {message}");
let control = LoopControl { cancelled: &cancelled, progress: &progress };
let candidates = find_loop_suggestions(paths.len(), 30, |index| {
    Ok(image::open(&paths[index])?.to_rgb8())
}, &control)?;
# Ok(())
# }
```

Loop candidates retain chronological frame order and describe both end-to-start closure and abrupt internal joins. `LoopPlan` is independent of file formats: hosts can use its frame map for previews, new collections, or exports. Estimated scores should be checked in playback, especially when scenes differ strongly.

## Conversion and migration notes

- The CLI rejects aliased source and destination directories. In the Rust API,
  passing `keep_images = false` for in-place directory conversion still removes
  source PNGs after success. Separate input directories are preserved.
- Use a fresh destination for each clip. Video conversion replaces the files
  it produces and preserves unrelated files. Reusing an old frame directory
  can leave extra numbered frames from a longer clip.
- Video extraction selects the width from `VideoOptions.columns`. The conversion
  result and details file report that width. Directory conversion uses
  `ConversionOptions.columns`. Generated `frame_` numbers of at least four
  digits sort numerically even past 9999. Short names retain lexical order.
- Use a nonempty printable ASCII ramp and a finite positive font ratio.
  Single-size background fitting with color output also accepts an empty
  ramp, which selects a space as the only candidate.
  Foreground grids support up to 16,777,216 cells. CPU background fitting
  limits the resized RGB buffer to 2,147,483,647 bytes. Metal allows 262,144
  cells. Movie input frames must share a grid. Validate user-built frames
  with `ImageFrame::try_cframe_bytes` before storing them.
- Explicit `use_colors = Some(false)` renders white glyphs on black, including
  frames with background colors. Leave the override unset for automatic color.
  Identical visual loop matches now score exactly 1.0.
