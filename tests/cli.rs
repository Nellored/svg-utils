use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="7" fill="red"/></svg>"#;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "svg-utils-cli-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_svg-utils"))
            .args(args)
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(text) = stdin {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        } else {
            drop(child.stdin.take());
        }
        child.wait_with_output().unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn converts_file_inline_svg_and_stdin_without_prompts() {
    let dir = TempDir::new();
    fs::write(dir.0.join("input.svg"), SVG).unwrap();
    for (args, stdin, file, format) in [
        (
            vec!["input.svg", "-s", "256x128", "-o", "file.png"],
            None,
            "file.png",
            image::ImageFormat::Png,
        ),
        (
            vec![
                "--input",
                SVG,
                "--size=256x128",
                "--format=jpg",
                "-o",
                "inline",
            ],
            None,
            "inline.jpg",
            image::ImageFormat::Jpeg,
        ),
        (
            vec!["-", "--size", "256x128", "--output", "stdin.ico"],
            Some(SVG),
            "stdin.ico",
            image::ImageFormat::Ico,
        ),
    ] {
        let result = dir.run(&args, stdin);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!String::from_utf8_lossy(&result.stdout).contains("SVG >"));
        let bytes = fs::read(dir.0.join(file)).unwrap();
        let image = image::load_from_memory_with_format(&bytes, format).unwrap();
        assert_eq!((image.width(), image.height()), (256, 128));
    }
}

#[test]
fn errors_do_not_prompt_or_overwrite_existing_files() {
    let dir = TempDir::new();
    fs::write(dir.0.join("existing.png"), b"keep me").unwrap();
    for args in [
        vec![SVG, "-o", "existing.png"],
        vec![SVG, "-s", "0x16"],
        vec![SVG, "-s", "512x512", "-f", "ico"],
        vec!["<svg><broken></svg>"],
        vec!["missing.svg"],
        vec!["--unknown"],
    ] {
        let result = dir.run(&args, None);
        assert!(!result.status.success(), "{args:?}");
        assert!(!String::from_utf8_lossy(&result.stdout).contains("SVG >"));
    }
    assert_eq!(fs::read(dir.0.join("existing.png")).unwrap(), b"keep me");
    assert!(!dir.0.join("output.png").exists());
}

#[test]
fn help_version_defaults_and_interactive_mode() {
    let dir = TempDir::new();
    let help = dir.run(&["--help"], None);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--size"));
    assert!(dir.run(&["--version"], None).status.success());
    assert!(dir.run(&[SVG], None).status.success());
    let image = image::open(dir.0.join("output.png")).unwrap();
    assert_eq!((image.width(), image.height()), (32, 32));
    let interactive = dir.run(&[], Some(&format!("{SVG}\n\n3\ninteractive.png\n")));
    assert!(interactive.status.success());
    let image = image::open(dir.0.join("interactive.png")).unwrap();
    assert_eq!((image.width(), image.height()), (32, 16));
}

#[test]
fn atlas_order_gaps_empty_cells_and_interactive() {
    let dir = TempDir::new();
    for (name, color) in [("a.svg", "red"), ("b.svg", "blue"), ("c.svg", "lime")] {
        fs::write(dir.0.join(name), format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="{color}"/></svg>"#)).unwrap();
    }
    let result = dir.run(
        &[
            "atlas",
            "a.svg",
            "b.svg",
            "c.svg",
            "-s",
            "2x2",
            "--lines=2",
            "--gap=1",
        ],
        None,
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image = image::open(dir.0.join("atlas.png")).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (5, 5));
    assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(3, 0).0, [0, 0, 255, 255]);
    assert_eq!(image.get_pixel(0, 3).0, [0, 255, 0, 255]);
    for (x, y) in [(2, 0), (0, 2), (3, 3)] {
        assert_eq!(image.get_pixel(x, y).0, [0; 4]);
    }
    let result = dir.run(
        &["atlas", "a.svg", "--input=b.svg", "-s", "2x2", "-o", "row"],
        None,
    );
    assert!(result.status.success());
    let image = image::open(dir.0.join("row.png")).unwrap();
    assert_eq!((image.width(), image.height()), (4, 2));
    let result = dir.run(
        &["atlas"],
        Some("a.svg\nb.svg\n\n2x2\n\n\ninteractive.png\n"),
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(dir.0.join("interactive.png").exists());
    let original = fs::read(dir.0.join("atlas.png")).unwrap();
    assert!(!dir.run(&["atlas", "a.svg"], None).status.success());
    assert_eq!(fs::read(dir.0.join("atlas.png")).unwrap(), original);
}

#[test]
fn atlas_rejects_bad_options_and_sources() {
    let dir = TempDir::new();
    for args in [
        vec!["atlas", "--size=2x2"],
        vec!["atlas", SVG, "--lines=0"],
        vec!["atlas", SVG, "--lines=2"],
        vec!["atlas", SVG, "--gap=-1"],
        vec!["atlas", SVG, "--gap=1.5"],
        vec!["atlas", SVG, "--lines=1", "--lines=1"],
        vec!["atlas", SVG, "-o", "bad.jpg"],
        vec!["atlas", SVG, "missing.svg"],
        vec!["atlas", SVG, "<svg><broken></svg>"],
        vec!["atlas", SVG, SVG, "--gap=4294967295"],
    ] {
        let result = dir.run(&args, None);
        assert!(!result.status.success(), "{args:?}");
        assert!(!dir.0.join("atlas.png").exists());
    }
    assert!(dir.run(&["atlas", "--help"], None).status.success());
}

#[test]
fn square_atlas_dimensions_padding_and_validation() {
    let dir = TempDir::new();
    let result = dir.run(
        &["atlas", SVG, SVG, "--square", "-s", "2x2", "--gap=1"],
        None,
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image = image::open(dir.0.join("atlas.png")).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (5, 5));
    assert_eq!(image.get_pixel(0, 3).0, [0; 4]);
    for options in [vec!["--lines=1"], vec!["--square"], vec!["-s", "2x3"]] {
        let mut args = vec!["atlas", SVG, "--square", "-o", "invalid.png"];
        args.extend(options);
        assert!(!dir.run(&args, None).status.success());
        assert!(!dir.0.join("invalid.png").exists());
    }
}

#[test]
fn mixed_atlas_png_modes_and_transparency() {
    let dir = TempDir::new();
    let png = image::RgbaImage::from_pixel(4, 2, image::Rgba([255, 0, 0, 128]));
    png.save(dir.0.join("wide.png")).unwrap();
    let result = dir.run(
        &[
            "atlas",
            SVG,
            "wide.png",
            "--mode=svg+png",
            "-s",
            "4x4",
            "--gap=1",
        ],
        None,
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let atlas = image::open(dir.0.join("atlas.png")).unwrap().to_rgba8();
    assert_eq!(atlas.dimensions(), (9, 4));
    assert_eq!(atlas.get_pixel(5, 0).0, [0; 4]);
    assert_eq!(atlas.get_pixel(5, 1).0, [255, 0, 0, 128]);
    assert_eq!(atlas.get_pixel(4, 1).0, [0; 4]);
    assert!(
        dir.run(&["atlas", "wide.png", "--mode=png", "-o", "png.png"], None)
            .status
            .success()
    );
    assert!(
        dir.run(&["atlas", SVG, "--mode=svg", "-o", "svg.png"], None)
            .status
            .success()
    );
    for args in [
        vec!["wide.png", "--mode=svg"],
        vec![SVG, "--mode=png"],
        vec![SVG, "--mode=bad"],
        vec![SVG, "--mode=png", "--mode=png"],
    ] {
        let mut command = vec!["atlas", "-o", "invalid.png"];
        command.extend(args);
        assert!(!dir.run(&command, None).status.success());
        assert!(!dir.0.join("invalid.png").exists());
    }
}

#[test]
fn directory_and_lua_share_order_and_geometry() {
    let dir = TempDir::new();
    fs::create_dir(dir.0.join("icons")).unwrap();
    fs::create_dir_all(dir.0.join("materials/ui")).unwrap();
    fs::write(dir.0.join("icons/b's.SVG"), SVG).unwrap();
    fs::write(dir.0.join("icons/skip.txt"), "skip").unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255]))
        .save(dir.0.join("icons/a.png"))
        .unwrap();
    let result = dir.run(
        &[
            "atlas",
            "icons",
            "--lua",
            "--square",
            "-s",
            "8",
            "--gap",
            "2",
            "-o",
            "materials/ui/test",
        ],
        None,
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let lua = fs::read_to_string(dir.0.join("materials/ui/test.lua")).unwrap();
    for field in [
        "Path = 'ui/test.png'",
        "Columns = 2",
        "Rows = 2",
        "Gap = 2",
        "['a'] = 1",
        r"['b\'s'] = 2",
    ] {
        assert!(lua.contains(field), "{lua}");
    }
    let img = image::open(dir.0.join("materials/ui/test.png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(img.dimensions(), (18, 18));
    assert_eq!(img.get_pixel(4, 4).0, [0, 255, 0, 255]);
    assert_eq!(img.get_pixel(14, 4).0, [255, 0, 0, 255]);
    assert!(
        dir.run(&["atlas", "icons", "--mode", "svg", "--lua"], None)
            .status
            .success()
    );
    assert!(
        !fs::read_to_string(dir.0.join("atlas.lua"))
            .unwrap()
            .contains("['a']")
    );
}
