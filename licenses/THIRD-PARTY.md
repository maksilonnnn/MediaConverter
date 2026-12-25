# Сторонние компоненты / Third-party components

MediaConverter 0.1.0 использует следующие сторонние компоненты. Разделы ниже относятся к файлам, входящим в установленный пакет.

## FFmpeg

- `engine\ffmpeg.exe`, `engine\ffprobe.exe` — закреплённая сборка **FFmpeg 9.1-essentials_build-www.gyan.dev** (2026-11-20), лицензия **GPL-3.0-or-later**.
- Страница сборки: <https://www.gyan.dev/ffmpeg/builds/>; исходный код: <https://github.com/FFmpeg/FFmpeg/commit/74e4393595>.
- Текст лицензии: `FFmpeg-GPL-3.0.txt` (GNU GPL v3).
- FFmpeg — отдельная программа; MediaConverter запускает её как дочерний процесс и не компонует её библиотеки. Точная версия, SHA-256 и URL архива зафиксированы в `engine.lock.json`.

## Шрифт

- **PT Sans Regular** © 2010 ParaType Ltd., лицензия **SIL Open Font License 1.1**; текст: `OFL.txt` (исходно `assets\fonts\OFL.txt`).

## Rust crates

Ниже перечислены сторонние Rust-крейты, статически скомпонованные в поставляемые бинарники `MediaConverter.exe` и `MediaConverterShell.dll` (обычные и сборочные зависимости для `x86_64-pc-windows-gnu` по `Cargo.lock`; крейты только для тестов в поставку не входят). Для каждой строки указаны имя с версией, выражение лицензии SPDX из метаданных пакета и адрес проекта. Тексты MIT и Apache-2.0 лежат в `LICENSE-MIT` и `LICENSE-APACHE`; тексты остальных лицензий доступны в соответствующих проектах.

| Crate | License (SPDX) | Project |
|---|---|---|
| accesskit v0.25.2 | MIT OR Apache-2.0 | <https://github.com/AccessKit/accesskit> |
| adler2 v2.0.1 | 0BSD OR MIT OR Apache-2.0 | <https://github.com/oyvindln/adler2> |
| ahash v0.8.17 | MIT OR Apache-2.0 | <https://github.com/tkaitchuck/ahash> |
| anstream v1.0.1 | MIT OR Apache-2.0 | <https://github.com/rust-cli/anstyle.git> |
| anstyle v1.0.15 | MIT OR Apache-2.0 | <https://github.com/rust-cli/anstyle.git> |
| anstyle-parse v1.0.1 | MIT OR Apache-2.0 | <https://github.com/rust-cli/anstyle.git> |
| anstyle-query v1.1.6 | MIT OR Apache-2.0 | <https://github.com/rust-cli/anstyle.git> |
| anstyle-wincon v3.0.12 | MIT OR Apache-2.0 | <https://github.com/rust-cli/anstyle.git> |
| arrayvec v0.7.9 | MIT OR Apache-2.0 | <https://github.com/bluss/arrayvec> |
| autocfg v1.5.2 | Apache-2.0 OR MIT | <https://github.com/cuviper/autocfg> |
| bitflags v2.13.2 | MIT OR Apache-2.0 | <https://github.com/bitflags/bitflags> |
| block-buffer v0.10.4 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/utils> |
| bytemuck v1.25.2 | Zlib OR Apache-2.0 OR MIT | <https://github.com/Lokathor/bytemuck> |
| bytemuck_derive v1.12.1 (proc-macro) | Zlib OR Apache-2.0 OR MIT | <https://github.com/Lokathor/bytemuck> |
| byteorder-lite v0.1.0 | Unlicense OR MIT | <https://github.com/image-rs/byteorder-lite> |
| cfg_aliases v0.2.2 | MIT | <https://github.com/katharostech/cfg_aliases> |
| cfg-if v1.0.5 | MIT OR Apache-2.0 | <https://github.com/rust-lang/cfg-if> |
| clap v4.6.10 | MIT OR Apache-2.0 | <https://github.com/clap-rs/clap> |
| clap_builder v4.6.10 | MIT OR Apache-2.0 | <https://github.com/clap-rs/clap> |
| clap_derive v4.6.9 (proc-macro) | MIT OR Apache-2.0 | <https://github.com/clap-rs/clap> |
| clap_lex v1.1.2 | MIT OR Apache-2.0 | <https://github.com/clap-rs/clap> |
| color v0.3.3 | Apache-2.0 OR MIT | <https://github.com/linebender/color> |
| colorchoice v1.0.6 | MIT OR Apache-2.0 | <https://github.com/rust-cli/anstyle.git> |
| cpufeatures v0.2.17 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/utils> |
| crc32fast v1.5.6 | MIT OR Apache-2.0 | <https://github.com/srijs/rust-crc32fast> |
| crypto-common v0.1.7 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/traits> |
| cursor-icon v1.2.0 | MIT OR Apache-2.0 OR Zlib | <https://github.com/rust-windowing/cursor-icon> |
| digest v0.10.7 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/traits> |
| document-features v0.2.12 (proc-macro) | MIT OR Apache-2.0 | <https://github.com/slint-ui/document-features> |
| dpi v0.1.2 | Apache-2.0 AND MIT | <https://github.com/rust-windowing/winit> |
| ecolor v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui> |
| eframe v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/main/crates/eframe> |
| egui v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui> |
| egui_glow v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/main/crates/egui_glow> |
| egui-winit v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/main/crates/egui-winit> |
| either v1.19.0 | MIT OR Apache-2.0 | <https://github.com/rayon-rs/either> |
| emath v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/main/crates/emath> |
| epaint v0.38.1 | MIT OR Apache-2.0 | <https://github.com/emilk/egui/tree/main/crates/epaint> |
| epaint_default_fonts v0.38.1 | (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 | <https://github.com/emilk/egui/tree/main/crates/epaint_default_fonts> |
| euclid v0.22.14 | MIT OR Apache-2.0 | <https://github.com/servo/euclid> |
| fdeflate v0.3.7 | MIT OR Apache-2.0 | <https://github.com/image-rs/fdeflate> |
| fearless_simd v1.3.0 | Apache-2.0 OR MIT | <https://github.com/linebender/fearless_simd> |
| fearless_simd_macros v0.1.0 (proc-macro) | Apache-2.0 OR MIT | <https://github.com/linebender/fearless_simd> |
| flate2 v1.1.11 | MIT OR Apache-2.0 | <https://github.com/rust-lang/flate2-rs> |
| foldhash v0.2.0 | Zlib | <https://github.com/orlp/foldhash> |
| font-types v0.12.7 | MIT OR Apache-2.0 | <https://github.com/googlefonts/fontations> |
| generic-array v0.14.7 | MIT | <https://github.com/fizyk20/generic-array.git> |
| getrandom v0.4.4 | MIT OR Apache-2.0 | <https://github.com/rust-random/getrandom> |
| gl_generator v0.14.0 | Apache-2.0 | <https://github.com/brendanzab/gl-rs/> |
| glow v0.17.0 | MIT OR Apache-2.0 OR Zlib | <https://github.com/grovesNL/glow> |
| glutin v0.32.3 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| glutin_egl_sys v0.7.1 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| glutin_wgl_sys v0.6.1 | Apache-2.0 | <https://github.com/rust-windowing/glutin> |
| glutin-winit v0.5.0 | MIT | <https://github.com/rust-windowing/glutin> |
| guillotiere v0.7.0 | MIT/Apache-2.0 | <https://github.com/nical/guillotiere> |
| harfrust v0.15.0 | MIT | <https://github.com/harfbuzz/harfrust> |
| hashbrown v0.17.2 | MIT OR Apache-2.0 | <https://github.com/rust-lang/hashbrown> |
| heck v0.5.0 | MIT OR Apache-2.0 | <https://github.com/withoutboats/heck> |
| image v0.25.10 | MIT OR Apache-2.0 | <https://github.com/image-rs/image> |
| is_terminal_polyfill v1.70.2 | MIT OR Apache-2.0 | <https://github.com/polyfill-rs/is_terminal_polyfill> |
| itertools v0.15.0 | MIT OR Apache-2.0 | <https://github.com/rust-itertools/itertools> |
| itoa v1.0.19 | MIT OR Apache-2.0 | <https://github.com/dtolnay/itoa> |
| khronos_api v3.1.0 | Apache-2.0 | <https://github.com/brendanzab/gl-rs/> |
| kurbo v0.13.2 | Apache-2.0 OR MIT | <https://github.com/linebender/kurbo> |
| libloading v0.8.9 | ISC | <https://github.com/nagisa/rust_libloading/> |
| linebender_resource_handle v0.1.1 | Apache-2.0 OR MIT | <https://github.com/linebender/raw_resource_handle> |
| litrs v1.1.0 | MIT OR Apache-2.0 | <https://github.com/LukasKalbertodt/litrs> |
| lock_api v0.4.14 | MIT OR Apache-2.0 | <https://github.com/Amanieu/parking_lot> |
| log v0.4.35 | MIT OR Apache-2.0 | <https://github.com/rust-lang/log> |
| memchr v2.8.4 | Unlicense OR MIT | <https://github.com/BurntSushi/memchr> |
| miniz_oxide v0.8.9 | MIT OR Zlib OR Apache-2.0 | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| miniz_oxide v0.9.1 | MIT OR Zlib OR Apache-2.0 | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| moxcms v0.8.2 | BSD-3-Clause OR Apache-2.0 | <https://github.com/awxkee/moxcms.git> |
| nohash-hasher v0.2.0 | Apache-2.0 OR MIT | <https://github.com/paritytech/nohash-hasher> |
| num-traits v0.2.19 | MIT OR Apache-2.0 | <https://github.com/rust-num/num-traits> |
| once_cell v1.21.4 | MIT OR Apache-2.0 | <https://github.com/matklad/once_cell> |
| once_cell_polyfill v1.70.2 | MIT OR Apache-2.0 | <https://github.com/polyfill-rs/once_cell_polyfill> |
| parking_lot v0.12.5 | MIT OR Apache-2.0 | <https://github.com/Amanieu/parking_lot> |
| parking_lot_core v0.9.12 | MIT OR Apache-2.0 | <https://github.com/Amanieu/parking_lot> |
| peniko v0.6.1 | Apache-2.0 OR MIT | <https://github.com/linebender/peniko> |
| pin-project-lite v0.2.19 | Apache-2.0 OR MIT | <https://github.com/taiki-e/pin-project-lite> |
| png v0.18.1 | MIT OR Apache-2.0 | <https://github.com/image-rs/image-png> |
| polycool v0.4.0 | MIT OR Apache-2.0 | <https://github.com/linebender/kurbo> |
| proc-macro2 v1.0.107 | MIT OR Apache-2.0 | <https://github.com/dtolnay/proc-macro2> |
| profiling v1.0.18 | MIT OR Apache-2.0 | <https://github.com/aclysma/profiling> |
| pxfm v0.2.2 | BSD-3-Clause OR Apache-2.0 | <https://github.com/awxkee/pxfm> |
| quote v1.0.47 | MIT OR Apache-2.0 | <https://github.com/dtolnay/quote> |
| raw-window-handle v0.6.2 | MIT OR Apache-2.0 OR Zlib | <https://github.com/rust-windowing/raw-window-handle> |
| read-fonts v0.46.0 | MIT OR Apache-2.0 | <https://github.com/googlefonts/fontations> |
| scopeguard v1.2.0 | MIT OR Apache-2.0 | <https://github.com/bluss/scopeguard> |
| self_cell v1.3.0 | Apache-2.0 OR GPL-2.0-only | <https://github.com/Voultapher/self_cell> |
| serde v1.0.230 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde_core v1.0.230 | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde_derive v1.0.230 (proc-macro) | MIT OR Apache-2.0 | <https://github.com/serde-rs/serde> |
| serde_json v1.0.157 | MIT OR Apache-2.0 | <https://github.com/serde-rs/json> |
| sha2 v0.10.9 | MIT OR Apache-2.0 | <https://github.com/RustCrypto/hashes> |
| simd-adler32 v0.3.10 | MIT | <https://github.com/mcountryman/simd-adler32> |
| skrifa v0.49.0 | MIT OR Apache-2.0 | <https://github.com/googlefonts/fontations> |
| smallvec v1.16.7 | MIT OR Apache-2.0 | <https://github.com/smallvec/smallvec> |
| smol_str v0.2.2 | MIT OR Apache-2.0 | <https://github.com/rust-analyzer/smol_str> |
| stable_deref_trait v1.2.1 | MIT OR Apache-2.0 | <https://github.com/storyyeller/stable_deref_trait> |
| static_assertions v1.1.0 | MIT OR Apache-2.0 | <https://github.com/nvzqz/static-assertions-rs> |
| strsim v0.11.1 | MIT | <https://github.com/rapidfuzz/strsim-rs> |
| syn v2.0.119 | MIT OR Apache-2.0 | <https://github.com/dtolnay/syn> |
| syn v3.0.10 | MIT OR Apache-2.0 | <https://github.com/dtolnay/syn> |
| synstructure v0.14.0 | MIT | <https://github.com/mystor/synstructure> |
| thiserror v2.0.21 | MIT OR Apache-2.0 | <https://github.com/dtolnay/thiserror> |
| thiserror-impl v2.0.21 (proc-macro) | MIT OR Apache-2.0 | <https://github.com/dtolnay/thiserror> |
| tracing v0.1.45 | MIT | <https://github.com/tokio-rs/tracing> |
| tracing-core v0.1.37 | MIT | <https://github.com/tokio-rs/tracing> |
| typenum v1.20.1 | MIT OR Apache-2.0 | <https://github.com/paholg/typenum> |
| unicode-general-category v1.1.0 | Apache-2.0 | <https://github.com/yeslogic/unicode-general-category> |
| unicode-ident v1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | <https://github.com/dtolnay/unicode-ident> |
| unicode-properties v0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 | <https://github.com/unicode-rs/unicode-properties> |
| unicode-segmentation v1.14.0 | MIT OR Apache-2.0 | <https://github.com/unicode-rs/unicode-segmentation> |
| utf8parse v0.2.2 | Apache-2.0 OR MIT | <https://github.com/alacritty/vte> |
| uuid v1.29.3 | Apache-2.0 OR MIT | <https://github.com/uuid-rs/uuid> |
| vello_common v0.4.0 | Apache-2.0 OR MIT | <https://github.com/linebender/vello> |
| vello_cpu v0.4.0 | Apache-2.0 OR MIT | <https://github.com/linebender/vello> |
| version_check v0.9.5 | MIT/Apache-2.0 | <https://github.com/SergioBenitez/version_check> |
| web-time v1.1.0 | MIT OR Apache-2.0 | <https://github.com/daxpedda/web-time> |
| windows v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows_x86_64_gnu v0.52.6 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-collections v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-core v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-future v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-implement v0.101.0 (proc-macro) | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-interface v0.101.0 (proc-macro) | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-link v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-link v0.2.1 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-numerics v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-reference v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-result v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-strings v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-sys v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-sys v0.52.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-sys v0.61.2 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-targets v0.52.6 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-threading v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| windows-time v0.101.0 | MIT OR Apache-2.0 | <https://github.com/microsoft/windows-rs> |
| winit v0.30.13 | Apache-2.0 | <https://github.com/rust-windowing/winit> |
| xml-rs v0.8.29 | MIT | <https://github.com/kornelski/xml-rs> |
| yoke v0.8.4 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| yoke-derive v0.8.4 (proc-macro) | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerocopy v0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | <https://github.com/google/zerocopy> |
| zerofrom v0.1.8 | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zerofrom-derive v0.1.8 (proc-macro) | Unicode-3.0 | <https://github.com/unicode-org/icu4x> |
| zmij v1.0.23 | MIT | <https://github.com/dtolnay/zmij> |
