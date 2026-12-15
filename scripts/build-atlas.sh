#!/usr/bin/env bash
set -euo pipefail

# Output is saved beside this script, regardless of the current directory.
script_dir=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
if ! command -v svg-utils >/dev/null; then
    echo 'Установите svg-utils из папки проекта командой cargo install --path . --locked' >&2
    exit 1
fi

IFS= read -r -p 'Папка с SVG/PNG: ' input_dir
if [[ ! -d "$input_dir" ]]; then
    printf 'Ошибка: папка не существует: %s\n' "$input_dir" >&2
    exit 1
fi

IFS= read -r -p 'Имя выходного PNG (например lucide.png): ' output_name
if [[ -z "$output_name" || "$output_name" == */* || "$output_name" == '.' || "$output_name" == '..' ]]; then
    printf 'Ошибка: введите имя файла без пути.\n' >&2
    exit 1
fi
if [[ "${output_name,,}" != *.png ]]; then
    output_name+='.png'
fi
output_path="$script_dir/$output_name"
lua_path="${output_path%.*}.lua"
if [[ -e "$lua_path" || -L "$lua_path" ]]; then
    printf 'Ошибка: файл уже существует: %s\nВыберите другое имя или переместите существующий файл.\n' "$lua_path" >&2
    exit 1
fi
if [[ -e "$output_path" || -L "$output_path" ]]; then
    printf 'Ошибка: файл уже существует: %s\nВыберите другое имя или переместите существующий файл.\n' "$output_path" >&2
    exit 1
fi

while true; do
    IFS= read -r -p 'Размер иконки в пикселях [32]: ' icon_size
    icon_size=${icon_size:-32}
    if [[ "$icon_size" =~ ^[1-9][0-9]*$ ]]; then
        break
    fi
    printf 'Введите положительное целое число, например 32 или 64.\n' >&2
done

while true; do
    IFS= read -r -p 'Режим: svg+png / svg / png [svg+png]: ' mode
    mode=${mode:-svg+png}
    case "$mode" in
        svg+png|svg|png) break ;;
        *) printf 'Выберите svg+png, svg или png.\n' >&2 ;;
    esac
done

svg-utils atlas --mode "$mode" --size "$icon_size" --square --lua --output "$output_path" -- "$input_dir"
