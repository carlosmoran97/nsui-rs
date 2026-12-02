#!/bin/bash
# Build/download only the host packaging utilities. The application itself is Rust.
set -euo pipefail
task_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$task_root"
test "$(uname -s)" = Darwin && test "$(uname -m)" = arm64
mkdir -p tools/native tools/upstream
curl -fL https://github.com/3DSGuy/Project_CTR/releases/download/makerom-v0.19.0/makerom-v0.19.0-macos_arm64.zip -o tools/makerom.zip
curl -fL https://github.com/3DSGuy/Project_CTR/releases/download/ctrtool-v1.3.0/ctrtool-v1.3.0-macos_arm64.zip -o tools/ctrtool.zip
unzip -o tools/makerom.zip -d tools/native
unzip -o tools/ctrtool.zip -d tools/native
if ! test -d tools/upstream/Project_CTR/.git; then git clone --no-checkout https://github.com/3DSGuy/Project_CTR.git tools/upstream/Project_CTR; fi
git -C tools/upstream/Project_CTR checkout e8f5f529c54ff9b22a2491a480ffa69206bf7b19
if git -C tools/upstream/Project_CTR apply --check "$task_root/tools/patches/makerom-title-version.patch"; then
    git -C tools/upstream/Project_CTR apply "$task_root/tools/patches/makerom-title-version.patch"
else
    git -C tools/upstream/Project_CTR apply --reverse --check "$task_root/tools/patches/makerom-title-version.patch"
fi
make -C tools/upstream/Project_CTR/makerom deps -j 8
make -C tools/upstream/Project_CTR/makerom -j 8
cp tools/upstream/Project_CTR/makerom/bin/makerom tools/native/makerom
if ! test -d tools/upstream/3dstool/.git; then git clone --no-checkout https://github.com/dnasdw/3dstool.git tools/upstream/3dstool; fi
git -C tools/upstream/3dstool checkout e31a569b130d30eccd3f41ef5691cb2aca77e4f6
if ! test -d tools/upstream/bannertool/.git; then git clone --no-checkout https://github.com/Epicpkmn11/bannertool.git tools/upstream/bannertool; fi
git -C tools/upstream/bannertool checkout 51dac927a4c43de769900d91fd3cb6142295263f
task_ssl="$(brew --prefix openssl@3)"
cmake -S tools/upstream/3dstool -B tools/upstream/3dstool/build-arm64 \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DUSE_DEP=OFF \
    "-DCMAKE_CXX_FLAGS=-I$task_ssl/include" "-DCMAKE_EXE_LINKER_FLAGS=-L$task_ssl/lib"
cmake --build tools/upstream/3dstool/build-arm64 -j 8
cp tools/upstream/3dstool/bin/Release/3dstool tools/native/3dstool
clang++ -std=c++11 -O2 -DVERSION_MAJOR=1 -DVERSION_MINOR=2 -DVERSION_MICRO=2 \
    tools/upstream/bannertool/source/*.cpp tools/upstream/bannertool/source/3ds/*.cpp \
    tools/upstream/bannertool/source/pc/*.cpp -x c++ \
    tools/upstream/bannertool/source/pc/stb_image.c tools/upstream/bannertool/source/pc/stb_vorbis.c \
    -o tools/native/bannertool
cp "$task_ssl/lib/libssl.3.dylib" "$task_ssl/lib/libcrypto.3.dylib" tools/native/
install_name_tool -change "$task_ssl/lib/libssl.3.dylib" @loader_path/libssl.3.dylib \
    -change "$task_ssl/lib/libcrypto.3.dylib" @loader_path/libcrypto.3.dylib tools/native/3dstool
install_name_tool -change "$task_ssl/lib/libcrypto.3.dylib" @loader_path/libcrypto.3.dylib tools/native/libssl.3.dylib
touch tools/native/ignore_3dstool.txt
chmod +x tools/native/3dstool tools/native/makerom tools/native/ctrtool tools/native/bannertool
codesign --force --sign - tools/native/libcrypto.3.dylib tools/native/libssl.3.dylib tools/native/3dstool
