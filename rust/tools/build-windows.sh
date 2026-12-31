#!/usr/bin/env bash
# Cross-compiles PokeSight for 64-bit Windows from Linux (Debian/Ubuntu) into one self-contained .exe:
# Tesseract and Leptonica are built here as static MinGW libraries and linked in, and the OCR models are
# embedded by build.rs, so the .exe needs nothing but Windows' own DLLs.
#
#   rust/tools/build-windows.sh            # result: rust/dist/PokeSight-win.zip
#
# Needs sudo (or root) the first time, to install MinGW, cmake and ninja with apt.
set -euo pipefail

LEPTONICA_VERSION=1.84.1
TESSERACT_VERSION=5.3.4
TARGET=x86_64-pc-windows-gnu

RUST_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORK="${POKESIGHT_WIN_WORK:-$RUST_DIR/target/windows-deps}"
PREFIX="$WORK/prefix"
DIST="$RUST_DIR/dist"
mkdir -p "$WORK/src" "$PREFIX/lib" "$DIST"

# 1. Tools.
if ! command -v x86_64-w64-mingw32-g++-posix >/dev/null || ! command -v cmake >/dev/null \
    || ! command -v ninja >/dev/null || ! command -v pkg-config >/dev/null || ! command -v zip >/dev/null; then
    SUDO=$([ "$(id -u)" = 0 ] && echo "" || echo sudo)
    $SUDO apt-get update
    $SUDO apt-get install -y mingw-w64 cmake ninja-build pkg-config clang zip curl
fi
rustup target add "$TARGET"

# 2. A CMake toolchain for MinGW with POSIX threads (Tesseract uses std::thread).
cat > "$WORK/mingw.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER x86_64-w64-mingw32-gcc-posix)
set(CMAKE_CXX_COMPILER x86_64-w64-mingw32-g++-posix)
set(CMAKE_RC_COMPILER x86_64-w64-mingw32-windres)
set(CMAKE_FIND_ROOT_PATH /usr/x86_64-w64-mingw32 $PREFIX)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
EOF

# 3. Leptonica, static, without image codecs: PokeSight hands Tesseract raw pixels.
if [ ! -f "$PREFIX/lib/liblept.a" ]; then
    [ -d "$WORK/src/leptonica" ] || git clone -q --depth 1 --branch "$LEPTONICA_VERSION" \
        https://github.com/DanBloomberg/leptonica "$WORK/src/leptonica"
    cmake -S "$WORK/src/leptonica" -B "$WORK/build/leptonica" -G Ninja \
        -DCMAKE_TOOLCHAIN_FILE="$WORK/mingw.cmake" -DCMAKE_INSTALL_PREFIX="$PREFIX" -DCMAKE_BUILD_TYPE=Release \
        -DBUILD_SHARED_LIBS=OFF -DBUILD_PROG=OFF -DSW_BUILD=OFF -DENABLE_ZLIB=OFF -DENABLE_PNG=OFF \
        -DENABLE_GIF=OFF -DENABLE_JPEG=OFF -DENABLE_TIFF=OFF -DENABLE_WEBP=OFF -DENABLE_OPENJPEG=OFF
    cmake --build "$WORK/build/leptonica"
    cmake --install "$WORK/build/leptonica"
    # leptonica-sys asks pkg-config for "lept" and links "lept".
    cp "$PREFIX/lib/libleptonica-$LEPTONICA_VERSION.a" "$PREFIX/lib/liblept.a"
    sed "s/-lleptonica-$LEPTONICA_VERSION/-llept/" "$PREFIX/lib/pkgconfig/lept_Release.pc" > "$PREFIX/lib/pkgconfig/lept.pc"
fi

# 4. Tesseract, static, library only in effect (its own tesseract.exe is built but unused).
if [ ! -f "$PREFIX/lib/libtesseract.a" ]; then
    [ -d "$WORK/src/tesseract" ] || git clone -q --depth 1 --branch "$TESSERACT_VERSION" \
        https://github.com/tesseract-ocr/tesseract "$WORK/src/tesseract"
    # Tesseract's CMake links "Ws2_32"; MinGW on Linux only has the lower-case file name.
    mkdir -p "$WORK/linkfix"
    ln -sf /usr/x86_64-w64-mingw32/lib/libws2_32.a "$WORK/linkfix/libWs2_32.a"
    cmake -S "$WORK/src/tesseract" -B "$WORK/build/tesseract" -G Ninja \
        -DCMAKE_TOOLCHAIN_FILE="$WORK/mingw.cmake" -DCMAKE_INSTALL_PREFIX="$PREFIX" -DCMAKE_PREFIX_PATH="$PREFIX" \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_EXE_LINKER_FLAGS="-L$WORK/linkfix" \
        -DBUILD_SHARED_LIBS=OFF -DBUILD_TRAINING_TOOLS=OFF -DBUILD_TESTS=OFF -DDISABLE_ARCHIVE=ON -DDISABLE_CURL=ON \
        -DDISABLE_TIFF=ON -DGRAPHICS_DISABLED=ON -DOPENMP_BUILD=OFF -DSW_BUILD=OFF \
        -DLeptonica_DIR="$PREFIX/lib/cmake/leptonica" \
        -DLEPT_TIFF_RESULT=1 -DLEPT_TIFF_RESULT__TRYRUN_OUTPUT=""
    cmake --build "$WORK/build/tesseract"
    cmake --install "$WORK/build/tesseract"
    # tesseract-sys links "tesseract", without the version suffix.
    cp "$PREFIX/lib/libtesseract${TESSERACT_VERSION%.*}.a" "$PREFIX/lib/libtesseract.a" 2>/dev/null \
        || cp "$PREFIX"/lib/libtesseract5*.a "$PREFIX/lib/libtesseract.a"
    sed -i 's/-ltesseract[0-9]*/-ltesseract/' "$PREFIX/lib/pkgconfig/tesseract.pc"
fi

# 5. PokeSight. The -sys crates' build scripts run on Linux and find the libraries through pkg-config.
GCC_INCLUDE="$(dirname "$(x86_64-w64-mingw32-gcc-posix -print-libgcc-file-name)")/include"
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig"
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc-posix
export CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++-posix
export BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_gnu="--target=x86_64-w64-mingw32 -I/usr/x86_64-w64-mingw32/include -I$GCC_INCLUDE"
# The C++ runtime of the static Tesseract, linked statically too, after the libraries that use it.
# Disable ASLR base relocations: GNU ld (MinGW binutils 2.42) emits bogus HIGHLOW base relocations for native PE TLS
# SECREL offsets introduced in Rust 1.101+, causing Windows ASLR to corrupt TLS offsets and crash on startup (0xc0000005).
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-static-libgcc -C link-arg=-l:libstdc++.a \
-C link-arg=-l:libwinpthread.a -C link-arg=-lmingwex -C link-arg=-lmsvcrt -C link-arg=-lkernel32 \
-C link-arg=-lgcc_eh -C link-arg=-lgcc \
-C link-arg=-Wl,--disable-dynamicbase -C link-arg=-Wl,--disable-high-entropy-va"
cargo build --manifest-path "$RUST_DIR/Cargo.toml" --release --target "$TARGET"

EXE="$RUST_DIR/target/$TARGET/release/pokesight.exe"
if x86_64-w64-mingw32-objdump -p "$EXE" | grep -qiE "DLL Name: lib(stdc|gcc|winpthread)"; then
    echo "error: $EXE still needs MinGW DLLs" >&2
    exit 1
fi

# 6. Package.
PACKAGE="$WORK/PokeSight-win"
rm -rf "$PACKAGE" "$DIST/PokeSight-win.zip" "$DIST/PokeSight.exe" "$DIST/latest.json"
mkdir -p "$PACKAGE"
cp "$EXE" "$PACKAGE/PokeSight.exe"
cat > "$PACKAGE/LEEME.txt" <<'EOF'
PokeSight (versión Rust) para Windows 10/11 de 64 bits

1. Descomprime la carpeta donde quieras.
2. Abre PokeSight.exe con doble clic. No hace falta instalar nada.
3. Si Windows dice "Windows protegió su PC", pulsa "Más información" y
   después "Ejecutar de todas formas". Sale porque el programa no está firmado.

Cuando sale una versión nueva, PokeSight la descarga solo y la usa al
reiniciarlo (se puede cambiar en Configuración).

Los ajustes se guardan en %APPDATA%\PokeSight, en el mismo formato que
la versión Java, así que tu equipo y tus áreas ya guardadas siguen valiendo.
EOF
(cd "$WORK" && zip -qr -9 "$DIST/PokeSight-win.zip" PokeSight-win)
# The files the app updates itself from (published on the windows-build branch): the bare exe and latest.json.
# POKESIGHT_NOTES: what's new, shown in the app.
cp "$EXE" "$DIST/PokeSight.exe"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$RUST_DIR/Cargo.toml" | head -1)
SIZE=$(stat -c %s "$DIST/PokeSight.exe")
SHA=$(sha256sum "$DIST/PokeSight.exe" | cut -d' ' -f1)
VERSION="$VERSION" SIZE="$SIZE" SHA="$SHA" NOTES="${POKESIGHT_NOTES:-}" python3 -c '
import json, os
print(json.dumps({"version": os.environ["VERSION"], "sha256": os.environ["SHA"], "size": int(os.environ["SIZE"]),
                  "notes": os.environ["NOTES"]}, ensure_ascii=False, indent=2))' > "$DIST/latest.json"
echo "Built $DIST/PokeSight-win.zip, $DIST/PokeSight.exe and $DIST/latest.json ($VERSION)"
