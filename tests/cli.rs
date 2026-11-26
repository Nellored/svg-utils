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
