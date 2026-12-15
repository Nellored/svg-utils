# svg-utils

Convert an SVG to PNG, JPG, or ICO, or pack a folder of SVG and PNG icons into one PNG atlas.

```sh
svg-utils logo.svg -s 256 -o logo.png
svg-utils atlas ./icons --square --lua -o ui.png
```

The second command creates `ui.png` and `ui.lua`. The Lua file tells you where each icon sits in the atlas.

## Install

You need Rust 1.88 or newer and Cargo.

```sh
git clone https://github.com/Nellored/svg-utils.git
cd svg-utils
cargo install --path . --locked
svg-utils --version
```

If your shell can't find `svg-utils`, add Cargo's bin directory to your PATH. On Linux and macOS, run `export PATH="$HOME/.cargo/bin:$PATH"`.

## Convert an SVG

The output extension sets the format. A single number gives you a square image. Use `WIDTHxHEIGHT` for a rectangle.

```sh
svg-utils logo.svg -s 256x128 -o banner.jpg
svg-utils logo.svg -s 48 -o favicon.ico
svg-utils - -s 64 -o logo.png < logo.svg
```

You can also pass an HTTP(S) URL or a quoted SVG string in place of a file. With no options, `svg-utils logo.svg` writes a 32×32 `output.png`.

Images fit inside the requested size without cropping or stretching. PNG and ICO keep transparency. JPG uses a white background. ICO supports up to 256×256 pixels.

## Build an atlas

Pass files in the order you want them to appear, or pass a folder to sort them by filename. The tool skips subfolders.

```sh
svg-utils atlas home.svg search.png settings.svg -s 32 --gap 2 -o toolbar.png
svg-utils atlas ./icons --mode svg --lines 2 -s 64 -o actions.png
svg-utils atlas ./icons --mode png --square -o sprites.png
```

The 100×32 toolbar has three 32×32 icons with two 2-pixel gaps and no outer padding.

| Option | What it does |
| --- | --- |
| `-s`, `--size` | Sets each icon's size. Defaults to 32×32. |
| `--mode` | Selects `svg`, `png`, or both (`svg+png`, the default). |
| `--lines N` | Arranges icons in N rows. Defaults to one row. |
| `--square` | Picks the smallest square grid that fits all icons. Requires square cells. Use it instead of `--lines`. |
| `--gap N` | Adds N transparent pixels between rows and columns. Defaults to 0. |
| `--lua` | Writes a Lua file next to the PNG. |
| `-o`, `--output` | Sets the output path. Defaults to `atlas.png`. |

Icons fill the grid from left to right, then top to bottom. Empty cells stay transparent. Save the atlas outside the input folder so the next run doesn't pick it up as another icon.

## Look up an icon in Lua

```sh
svg-utils atlas home.svg chevron-down.svg mouse.png --square --lua -o ui.png
```

This creates a 64×64 PNG and the following `ui.lua` file.

```lua
local atlas = {
    Path = 'ui.png',
    Columns = 2,
    Rows = 2,
    Width = 32,
    Height = 32,
    Icons = {
        ['home'] = 1,
        ['chevron-down'] = 2,
        ['mouse'] = 3,
    },
}

return atlas
```

Indices start at 1. To get the top-left pixel of an icon, subtract 1 first.

```lua
local atlas = dofile('ui.lua')
local i = atlas.Icons.mouse - 1
local gap = atlas.Gap or 0
local x = (i % atlas.Columns) * (atlas.Width + gap)
local y = math.floor(i / atlas.Columns) * (atlas.Height + gap)
print(x, y) -- 0, 32
```

Keys come from filenames without extensions, so `home.svg` and `home.png` need different names when you use `--lua`. For Garry's Mod, saving to `materials/unisono/ui.png` sets `Path` to `unisono/ui.png`.

## Interactive use

Run `svg-utils` or `svg-utils atlas` without arguments for prompts in Russian. For a square atlas with a Lua file, run `bash scripts/build-atlas.sh`. The script saves both files beside itself.

Use `svg-utils --help` or `svg-utils atlas --help` to see the available options.

## Limits

- Existing files are never overwritten.
- Each input file can be up to 16 MiB. The output image, including gaps and empty cells, can contain up to 16,777,216 pixels.
- SVG text uses system fonts. Embed images as data URLs because the renderer skips external image references.
